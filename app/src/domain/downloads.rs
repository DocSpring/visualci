//! Bulk downloads (sc-8869): a build's images as one tar.zst, for a close look at a big build on disk or for checks
//! of one's own. A job builds the archive and streams it to the bucket in parts; it's handed out as a presigned URL.
//! A ready download of the same build and filter from the last hour is handed out again. Free: it's a read of what was
//! already compared.
//!
//! The archive holds `<name>[@<platform>][/page-<n>]/{base,head,diff,regions}.<ext>` (`regions` is the head cropped to
//! the changed regions) and `manifest.json`, which lists every snapshot with its state, pages, changed fraction,
//! regions, files and URL. Snapshots are read through `effective_snapshots`, so a build that reads a group from an
//! earlier build downloads that group's images too.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use laravel::db;
use laravel::model::create;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use visualci_core::bundle;
use visualci_core::diff::Region;

use super::pages;
use crate::models::{Build, Diff, Download, Snapshot};
use crate::storage::BlobStore;

/// The most an archive may hold, compressed. A bigger one stops with an error that suggests a narrower glob.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// How long a ready download is handed out again.
pub const REUSE_MINUTES: i32 = 60;
/// How long the archive stays in the bucket (the URL itself lasts an hour from each request).
pub const KEEP_HOURS: i32 = 24;
/// A download still building after this long has stopped (a worker restart): the next request starts another.
pub const STALE_MINUTES: i32 = 15;
/// The bucket's parts: every part but the last must be at least 5 MiB.
const PART_BYTES: usize = 16 * 1024 * 1024;

/// What to put in the archive.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    /// Which snapshots: `changed` (the default), `added`, `removed`, `unchanged`, or `all`.
    #[serde(default)]
    pub state: Option<String>,
    /// Which images of each page: `base`, `head`, `diff`, `regions` (the head cropped to the changes). Default: base,
    /// head and diff.
    #[serde(default)]
    pub sides: Option<Vec<String>>,
    /// Only snapshots whose name matches this glob, like `v2/pdfjs/**`.
    #[serde(default)]
    pub glob: Option<String>,
}

pub const STATES: &[&str] = &["changed", "added", "removed", "unchanged", "all"];
pub const SIDES: &[&str] = &["base", "head", "diff", "regions"];

impl Filter {
    /// The filter with its defaults filled in and its sides in a fixed order, or an error that says what's wrong.
    ///
    /// # Errors
    /// For an unknown state or side, or a glob that doesn't parse.
    pub fn normalized(&self) -> Result<Self, String> {
        let state = self.state.clone().unwrap_or_else(|| "changed".to_string());
        if !STATES.contains(&state.as_str()) {
            return Err(format!("state must be one of {}", STATES.join(", ")));
        }
        let wanted = self.sides.clone().unwrap_or_else(|| vec!["base".into(), "head".into(), "diff".into()]);
        if let Some(bad) = wanted.iter().find(|s| !SIDES.contains(&s.as_str())) {
            return Err(format!("unknown side {bad:?}: sides are {}", SIDES.join(", ")));
        }
        let sides: Vec<String> =
            SIDES.iter().filter(|s| wanted.iter().any(|w| w == *s)).map(|s| (*s).to_string()).collect();
        if sides.is_empty() {
            return Err(format!("sides needs at least one of {}", SIDES.join(", ")));
        }
        let glob = self.glob.clone().filter(|g| !g.trim().is_empty());
        if let Some(g) = &glob {
            globset::Glob::new(g).map_err(|e| format!("glob {g:?}: {e}"))?;
        }
        Ok(Self { state: Some(state), sides: Some(sides), glob })
    }

    fn key(&self) -> String {
        visualci_core::sha256_hex(serde_json::to_string(self).unwrap_or_default().as_bytes())
    }

    fn wants(&self, side: &str) -> bool {
        self.sides.as_ref().is_some_and(|s| s.iter().any(|x| x == side))
    }
}

/// The download for this build and filter: a ready or building one from the last hour, or a new pending one (`true`
/// when it's new and needs a job).
///
/// # Errors
/// `Ok(Err(message))` for a filter that isn't valid; `Err` on a database error.
pub async fn request(build: &Build, filter: &Filter) -> laravel::Result<Result<(Download, bool), String>> {
    let filter = match filter.normalized() {
        Ok(f) => f,
        Err(m) => return Ok(Err(m)),
    };
    let key = filter.key();
    let (build_id, reuse, stale) = (build.id, REUSE_MINUTES, STALE_MINUTES);
    let recent: Option<Download> = db::query!(
        "SELECT * FROM downloads WHERE build_id = {build_id} AND filter_key = {key} AND ( \
           (state = 'ready' AND ready_at > now() - make_interval(mins => {reuse})) \
           OR (state IN ('pending', 'building') AND updated_at > now() - make_interval(mins => {stale}))) \
         ORDER BY created_at DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    if let Some(d) = recent {
        return Ok(Ok((d, false)));
    }
    let filter = serde_json::to_value(&filter).unwrap_or_default();
    let created = create!(Download {
        pid: laravel::str::uuid7(),
        build_id: build_id,
        filter: filter,
        filter_key: key,
        state: "pending",
    })
    .await?;
    Ok(Ok((created, true)))
}

/// What the API, MCP and the web app show: its state, and when it's ready the URL (an hour), files, size and the
/// manifest's summary.
#[must_use]
pub fn to_json(download: &Download, store: &BlobStore) -> serde_json::Value {
    let url =
        (download.state == "ready").then(|| download.object_key.as_deref().map(|k| store.object_url(k))).flatten();
    json!({
        "id": download.pid,
        "state": download.state,
        "filter": download.filter,
        "url": url,
        "files": download.files,
        "bytes": download.bytes,
        "summary": download.summary,
        "error": download.error,
    })
}

/// Build the archive and upload it. The download ends `ready`, or `failed` with the reason.
///
/// # Errors
/// On a database error (a failed build of the archive is recorded on the download, not returned).
pub async fn build(download: Download, store: &BlobStore) -> laravel::Result<()> {
    if download.state != "pending" {
        return Ok(());
    }
    let id = download.id;
    db::query!("UPDATE downloads SET state = 'building', updated_at = now() WHERE id = {id}").update().await?;
    let key = format!("downloads/{}.tar.zst", download.pid);
    match write_archive(store, &download, &key).await {
        Ok((files, bytes, summary)) => {
            let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
            db::query!(
                "UPDATE downloads SET state = 'ready', object_key = {key}, files = {files}, bytes = {bytes}, \
                   summary = {summary}, ready_at = now(), updated_at = now() WHERE id = {id}"
            )
            .update()
            .await?;
        }
        Err(e) => {
            tracing::warn!(download = %download.pid, error = %e, "building a download failed");
            db::query!("UPDATE downloads SET state = 'failed', error = {e}, updated_at = now() WHERE id = {id}")
                .update()
                .await?;
        }
    }
    Ok(())
}

/// Delete downloads older than [`KEEP_HOURS`] and their archives (retention runs it daily). Returns how many it
/// deleted.
///
/// # Errors
/// On a database error. An archive the store can't delete is logged and left for the next run.
pub async fn prune(store: Option<&BlobStore>) -> laravel::Result<u64> {
    let keep = KEEP_HOURS;
    let old: Vec<Download> =
        db::query!("SELECT * FROM downloads WHERE created_at < now() - make_interval(hours => {keep})")
            .select_as()
            .await?;
    let mut deleted = 0;
    for d in old {
        if let (Some(store), Some(key)) = (store, d.object_key.as_deref())
            && let Err(e) = store.delete_object(key).await
        {
            tracing::warn!(key, error = %e, "deleting an old download failed");
            continue;
        }
        let id = d.id;
        db::query!("DELETE FROM downloads WHERE id = {id}").delete().await?;
        deleted += 1;
    }
    Ok(deleted)
}

/// A `Write` the archive goes into, from which full parts are taken and uploaded.
#[derive(Clone, Default)]
struct Parts(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Parts {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().map_err(|_| std::io::Error::other("poisoned"))?.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Parts {
    /// The buffered bytes when there are at least `min` of them (all of them when `min` is 0).
    fn take(&self, min: usize) -> Option<Vec<u8>> {
        let mut buf = self.0.lock().ok()?;
        (buf.len() >= min && !buf.is_empty()).then(|| std::mem::take(&mut *buf))
    }
}

/// A path part made safe for a file name: `/` stays a directory separator, `.` and `..` parts and anything outside
/// letters, digits and a few marks become `_`.
fn path_part(name: &str) -> String {
    name.split('/')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let s: String =
                p.chars().map(|c| if c.is_alphanumeric() || " ._-()+=,@".contains(c) { c } else { '_' }).collect();
            if s == "." || s == ".." { "_".to_string() } else { s }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn extension(bytes: &[u8]) -> &'static str {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::WebP) => "webp",
        _ => "png",
    }
}

/// Margin around the changed regions in a `regions` file.
const CROP_MARGIN: u32 = 32;

/// The image cropped to its changed regions (with a margin) at full size, as PNG: a download's `regions` file. `None`
/// when the bytes don't decode or there are no regions.
fn crop_png(bytes: &[u8], regions: &[Region]) -> Option<Vec<u8>> {
    let img = visualci_core::image_hash::decode(bytes).ok()?;
    let (width, height) = (img.width(), img.height());
    let first = regions.first()?;
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x + first.width, first.y + first.height);
    for r in &regions[1..] {
        x0 = x0.min(r.x);
        y0 = y0.min(r.y);
        x1 = x1.max(r.x + r.width);
        y1 = y1.max(r.y + r.height);
    }
    let x0 = x0.saturating_sub(CROP_MARGIN).min(width.saturating_sub(1));
    let y0 = y0.saturating_sub(CROP_MARGIN).min(height.saturating_sub(1));
    let x1 = (x1 + CROP_MARGIN).min(width).max(x0 + 1);
    let y1 = (y1 + CROP_MARGIN).min(height).max(y0 + 1);
    let mut png = std::io::Cursor::new(Vec::new());
    img.crop_imm(x0, y0, x1 - x0, y1 - y0).write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

fn too_big() -> String {
    format!(
        "The archive would be larger than {} GB: download part of the build with a narrower glob (like `v2/**`) or \
         fewer sides",
        MAX_BYTES / (1024 * 1024 * 1024)
    )
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The snapshots the filter picks from the build: every one it holds or reads, but not its settings item or text
/// snapshots (they have no images).
async fn chosen(build: &Build, filter: &Filter) -> Result<Vec<Snapshot>, String> {
    let glob =
        filter.glob.as_deref().map(|g| globset::Glob::new(g).map(|g| g.compile_matcher())).transpose().map_err(text)?;
    let state = filter.state.clone().unwrap_or_else(|| "changed".to_string());
    Ok(super::snapshots::of_build(build.id)
        .await
        .map_err(text)?
        .into_iter()
        .filter(|s| s.platform != super::snapshots::CONFIG_PLATFORM && s.kind != "text")
        .filter(|s| state == "all" || s.state == state)
        .filter(|s| glob.as_ref().is_none_or(|g| g.is_match(&s.name)))
        .collect())
}

/// Write the archive to the bucket. Returns its files, its compressed size and the manifest's summary.
async fn write_archive(
    store: &BlobStore,
    download: &Download,
    key: &str,
) -> Result<(i32, u64, serde_json::Value), String> {
    let filter: Filter = serde_json::from_value(download.filter.clone()).map_err(text)?;
    let build = Build::find_or_fail(download.build_id).await.map_err(text)?;
    let chosen = chosen(&build, &filter).await?;
    let refs: Vec<&Snapshot> = chosen.iter().collect();
    let pages_of = pages::of_many(None, &refs).await.map_err(text)?;
    let diff_ids: Vec<i64> = pages_of.values().flatten().filter_map(|p| p.diff_id).collect();
    let mut diffs: HashMap<i64, Diff> = HashMap::new();
    for chunk in diff_ids.chunks(10_000) {
        for d in Diff::query().filter(Diff::id.is_in(chunk.to_vec())).get().await.map_err(text)? {
            diffs.insert(d.id, d);
        }
    }

    let parts = Parts::default();
    let mut writer = bundle::Writer::new(parts.clone()).map_err(text)?;
    let mut upload = store.start_multipart(key, "application/zstd").await.map_err(text)?;
    let mut sent: u64 = 0;
    let mut files = 0i32;
    let mut entries = Vec::new();
    let result: Result<(), String> = async {
        for s in &chosen {
            let mut dir = path_part(&s.name);
            if !s.platform.is_empty() {
                dir = format!("{dir}@{}", path_part(&s.platform));
            }
            let pages = pages_of.get(&s.id).map(Vec::as_slice).unwrap_or_default();
            let several = pages.len() > 1;
            let mut listed = Vec::new();
            for p in pages {
                let page_dir = if several { format!("{dir}/page-{}", p.position + 1) } else { dir.clone() };
                let diff = p.diff_id.and_then(|id| diffs.get(&id));
                let result = diff.and_then(super::diffs::result);
                let regions = result.as_ref().map(|r| r.regions.as_slice()).unwrap_or_default();
                let mut written = Vec::new();
                for side in SIDES {
                    if !filter.wants(side) {
                        continue;
                    }
                    let sha = match *side {
                        "base" => p.base_image.as_deref(),
                        "head" | "regions" => p.head_image.as_deref(),
                        _ => diff.and_then(|d| d.overlay_blob.as_deref()),
                    };
                    let Some(sha) = sha else { continue };
                    if *side == "regions" && regions.is_empty() {
                        continue;
                    }
                    let mut bytes = store.get(sha).await.map_err(text)?;
                    if *side == "regions" {
                        bytes = crop_png(&bytes, regions).unwrap_or(bytes);
                    }
                    let path = format!("{page_dir}/{side}.{}", extension(&bytes));
                    writer.add(&path, &bytes).map_err(text)?;
                    files += 1;
                    written.push(path);
                    if let Some(part) = parts.take(PART_BYTES) {
                        sent += part.len() as u64;
                        if sent > MAX_BYTES {
                            return Err(too_big());
                        }
                        upload.part(part).await.map_err(text)?;
                    }
                }
                listed.push(json!({
                    "position": p.position,
                    "state": p.state,
                    "changed_fraction": result.as_ref().map(|r| r.changed_fraction),
                    "regions": result.as_ref().map(|r| &r.regions),
                    "files": written,
                }));
            }
            entries.push(json!({
                "name": s.name,
                "platform": s.platform,
                "state": s.state,
                "path": dir,
                "pages": listed,
            }));
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        upload.abort().await;
        return Err(e);
    }
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for s in &chosen {
        *counts.entry(s.state.clone()).or_default() += 1;
    }
    let summary = json!({
        "build": build.number,
        "snapshots": chosen.len(),
        "by_state": counts,
        "names": chosen.iter().take(20).map(|s| &s.name).collect::<Vec<_>>(),
    });
    let manifest = json!({ "build": build.number, "commit": build.commit_sha, "filter": filter, "snapshots": entries });
    let finished = async {
        writer.add(bundle::MANIFEST, &serde_json::to_vec_pretty(&manifest).map_err(text)?).map_err(text)?;
        writer.finish().map_err(text)?;
        if let Some(last) = parts.take(0) {
            sent += last.len() as u64;
            if sent > MAX_BYTES {
                return Err(too_big());
            }
            upload.part(last).await.map_err(text)?;
        }
        Ok::<_, String>(())
    }
    .await;
    if let Err(e) = finished {
        upload.abort().await;
        return Err(e);
    }
    upload.complete().await.map_err(text)?;
    Ok((files + 1, sent, summary))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_parts_stay_inside_the_archive() {
        assert_eq!(path_part("v2/pdfjs/invoice page"), "v2/pdfjs/invoice page");
        assert_eq!(path_part("../../etc/passwd"), "_/_/etc/passwd");
        assert_eq!(path_part("/a//b:c"), "a/b_c");
    }

    #[test]
    fn a_filter_fills_its_defaults_and_refuses_what_it_does_not_know() {
        let f = Filter::default().normalized().unwrap();
        assert_eq!(f.state.as_deref(), Some("changed"));
        assert_eq!(f.sides, Some(vec!["base".into(), "head".into(), "diff".into()]));
        let same = Filter { sides: Some(vec!["diff".into(), "head".into(), "base".into()]), ..Default::default() };
        assert_eq!(same.normalized().unwrap().key(), f.key(), "the order of sides doesn't matter");
        assert!(Filter { state: Some("new".into()), ..Default::default() }.normalized().is_err());
        assert!(Filter { sides: Some(vec!["left".into()]), ..Default::default() }.normalized().is_err());
        assert!(Filter { glob: Some("a/[".into()), ..Default::default() }.normalized().is_err());
    }
}
