//! Bulk downloads (sc-8869): a build's images as one tar.zst, for a close look at a big build on disk or for checks
//! of one's own. A job builds the archive and streams it to the bucket in parts; it's handed out as a presigned URL.
//! A ready download of the same build and filter from the last hour is handed out again. Free: it's a read of what was
//! already compared.
//!
//! The archive holds `<name>[@<platform>][/page-<n>]/{base,head,diff,regions}.<ext>` (`regions` is the head cropped to
//! the changed regions) and `manifest.json`, which lists every snapshot with its state, pages, changed fraction,
//! regions, masked areas, files and URL.
//!
//! Requests never wait on the archive: the API and MCP queue the job and answer with the download's state at once (MCP
//! waits a few seconds at most, well inside the request's 30-second limit), and while it builds the answer shows its
//! progress (`progress.files` of `progress.total`). The job's timeout ([`crate::jobs::build_download`]) is above
//! [`BUILD_TIMEOUT`], so a big build's archive (VISUALCI-PROD-SERVER-8: 578 snapshots) ends `ready` or `failed` with
//! a reason, never cut off by the worker and left `building`. Snapshots are read through `effective_snapshots`, so a build that reads a
//! group from an earlier build downloads that group's images too.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use laravel::db;
use laravel::model::create;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use visualci_core::bundle;
use visualci_core::diff::DiffResult;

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
/// How long a failed download is handed out again, with its error, before a request for the same build and filter
/// starts another: a caller polling a download that failed sees why, rather than a new download starting from nothing
/// at each call (sc-11797).
pub const FAILED_MINUTES: i32 = 5;
/// How many downloads one project may have pending or building at once.
pub const MAX_BUILDING_PER_PROJECT: i64 = 3;
/// How long building one archive may take before it fails (an incomplete upload is cleared by the bucket's lifecycle
/// rule).
pub const BUILD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(14 * 60);
/// How often a building download saves its progress.
const PROGRESS_EVERY: std::time::Duration = std::time::Duration::from_secs(3);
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

/// Why a download wasn't started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The filter isn't valid.
    Invalid(String),
    /// The project already has [`MAX_BUILDING_PER_PROJECT`] downloads pending or building.
    Busy(String),
}

/// The download for this build and filter: a ready one from the last hour, one still building, one that failed in the
/// last [`FAILED_MINUTES`] (with its error), or a new pending one (`true` when it's new and needs a job). The same build
/// and filter get the same download until it's ready or has failed. A project has at most [`MAX_BUILDING_PER_PROJECT`]
/// building at once.
///
/// # Errors
/// `Ok(Err(_))` when it's refused; `Err` on a database error.
pub async fn request(build: &Build, filter: &Filter) -> laravel::Result<Result<(Download, bool), Refused>> {
    let filter = match filter.normalized() {
        Ok(f) => f,
        Err(m) => return Ok(Err(Refused::Invalid(m))),
    };
    let key = filter.key();
    let (build_id, reuse, stale, failed) = (build.id, REUSE_MINUTES, STALE_MINUTES, FAILED_MINUTES);
    let recent: Option<Download> = db::query!(
        "SELECT * FROM downloads WHERE build_id = {build_id} AND filter_key = {key} AND ( \
           (state = 'ready' AND ready_at > now() - make_interval(mins => {reuse})) \
           OR (state IN ('pending', 'building') AND updated_at > now() - make_interval(mins => {stale})) \
           OR (state = 'failed' AND updated_at > now() - make_interval(mins => {failed}))) \
         ORDER BY created_at DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    if let Some(d) = recent {
        return Ok(Ok((d, false)));
    }
    let project_id = build.project_id;
    let building: i64 = db::query!(
        "SELECT COUNT(*) FROM downloads d JOIN builds b ON b.id = d.build_id \
         WHERE b.project_id = {project_id} AND d.state IN ('pending', 'building') \
           AND d.updated_at > now() - make_interval(mins => {stale})"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    if building >= MAX_BUILDING_PER_PROJECT {
        return Ok(Err(Refused::Busy(format!(
            "{building} downloads are being built for this project: wait for one to finish (at most \
             {MAX_BUILDING_PER_PROJECT} at once)"
        ))));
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
        "progress": building(download).then(|| json!({ "files": download.files_done, "total": download.files_total })),
    })
}

/// Whether the download is still being built (or waits for its job).
#[must_use]
pub fn building(download: &Download) -> bool {
    matches!(download.state.as_str(), "pending" | "building")
}

/// "3 of 1,200 files": a building download's progress in words, for an answer that asks to call again.
#[must_use]
pub fn progress_words(download: &Download) -> String {
    match (download.state.as_str(), download.files_total) {
        ("pending", _) => "waiting for a worker to start it".to_string(),
        (_, Some(total)) => format!("{} of {total} files written", download.files_done),
        (_, None) => "counting its files".to_string(),
    }
}

/// Save how far the archive has got. It also refreshes `updated_at`, so a download that's making progress is never
/// taken for one a stopped job left behind. Best effort: a failed save is logged and the archive carries on, since
/// progress is only shown to the caller.
async fn save_progress(id: i64, done: i32, total: Option<i32>) {
    let saved = db::query!(
        "UPDATE downloads SET files_done = {done}, files_total = {total}, updated_at = now() WHERE id = {id}"
    )
    .update()
    .await;
    if let Err(e) = saved {
        tracing::warn!(download = id, error = %e, "couldn't save a download's progress; carrying on");
    }
}

/// Build the archive and upload it. The download ends `ready`, or `failed` with the reason.
///
/// # Errors
/// On a database error (a failed build of the archive is recorded on the download, not returned).
pub async fn build(download: Download, store: &BlobStore) -> laravel::Result<()> {
    let id = download.id;
    // One conditional update: a second job for the same download (a retry, a duplicate dispatch) finds it taken.
    let taken =
        db::query!("UPDATE downloads SET state = 'building', updated_at = now() WHERE id = {id} AND state = 'pending'")
            .update()
            .await?;
    if taken == 0 {
        return Ok(());
    }
    let key = format!("downloads/{}.tar.zst", download.pid);
    let written =
        tokio::time::timeout(BUILD_TIMEOUT, write_archive(store, &download, &key)).await.unwrap_or_else(|_| {
            Err(format!(
                "Building the archive took longer than {} minutes: download part of the build with a narrower glob",
                BUILD_TIMEOUT.as_secs() / 60
            ))
        });
    match written {
        Ok((files, bytes, summary)) => {
            let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
            db::query!(
                "UPDATE downloads SET state = 'ready', object_key = {key}, files = {files}, bytes = {bytes}, \
                   summary = {summary}, files_done = {files}, files_total = {files}, ready_at = now(), \
                   updated_at = now() WHERE id = {id}"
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
    /// The next `size` bytes, when that many are buffered: every part but the last must be the same size, or R2 refuses
    /// to complete the upload (sc-11797: every archive over one part failed with HTTP 400 once it was written).
    fn take_part(&self, size: usize) -> Option<Vec<u8>> {
        let mut buf = self.0.lock().ok()?;
        (buf.len() >= size).then(|| {
            let rest = buf.split_off(size);
            std::mem::replace(&mut *buf, rest)
        })
    }

    /// Whatever is still buffered, for the last part.
    fn rest(&self) -> Option<Vec<u8>> {
        let mut buf = self.0.lock().ok()?;
        (!buf.is_empty()).then(|| std::mem::take(&mut *buf))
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

/// The archive's paths so far, so every snapshot and page directory is one of its own. Names made safe can meet (`a:b`
/// and `a?b` are both `a_b`), a snapshot can be named like another's page (`x/page-2` beside page 2 of `x`), and a name
/// can be another's file (`x/head.png` beside `x`'s head image). A directory that would meet one already used, as a
/// directory or as a file, or whose files would meet a directory, is suffixed `~2`, `~3`… (the manifest names each
/// snapshot's paths).
#[derive(Default)]
struct Layout {
    /// Snapshot and page directories handed out.
    taken: std::collections::HashSet<String>,
    /// Every directory above a path handed out.
    parents: std::collections::HashSet<String>,
    /// Files a directory handed out may hold: `<dir>/<side>.<ext>`.
    files: std::collections::HashSet<String>,
}

const EXTENSIONS: &[&str] = &["png", "jpg", "webp"];

fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.char_indices().filter(|(_, c)| *c == '/').map(move |(i, _)| &path[..i])
}

impl Layout {
    fn planned_files(dir: &str) -> impl Iterator<Item = String> + '_ {
        SIDES.iter().flat_map(move |side| EXTENSIONS.iter().map(move |ext| format!("{dir}/{side}.{ext}")))
    }

    /// Whether `dir` can be handed out, holding files (`with_files`) or only page directories.
    fn free(&self, dir: &str, with_files: bool) -> bool {
        !self.taken.contains(dir)
            && !self.files.contains(dir)
            && !ancestors(dir).any(|a| self.files.contains(a))
            && (!with_files || Self::planned_files(dir).all(|f| !self.taken.contains(&f) && !self.parents.contains(&f)))
    }

    /// Hand out `dir`, or the first `dir~N` that's free.
    fn take(&mut self, dir: &str, with_files: bool) -> String {
        let chosen = if self.free(dir, with_files) {
            dir.to_string()
        } else {
            (2..).map(|n| format!("{dir}~{n}")).find(|d| self.free(d, with_files)).unwrap_or_else(|| dir.to_string())
        };
        self.parents.extend(ancestors(&chosen).map(str::to_string));
        if with_files {
            self.files.extend(Self::planned_files(&chosen));
        }
        self.taken.insert(chosen.clone());
        chosen
    }
}

fn extension(bytes: &[u8]) -> &'static str {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::WebP) => "webp",
        _ => "png",
    }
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

/// A page's files the filter wants, in the archive's order, each with the blob it's made from. The regions image is
/// left out when the page has no changed regions.
fn page_files<'a>(
    p: &'a pages::Page,
    diff: Option<&'a Diff>,
    result: Option<&DiffResult>,
    filter: &Filter,
) -> Vec<(&'static str, &'a str)> {
    let has_regions = || result.is_some_and(|r| !r.regions.is_empty());
    SIDES
        .iter()
        .filter(|side| filter.wants(side))
        .filter_map(|side| {
            let sha = match *side {
                "base" => p.base_image.as_deref(),
                "head" | "regions" => p.head_image.as_deref(),
                _ => diff.and_then(|d| d.overlay_blob.as_deref()),
            }?;
            (*side != "regions" || has_regions()).then_some((*side, sha))
        })
        .collect()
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
    // Each page's diff result, its regions as every surface shows them
    let mut results: HashMap<(i64, i32), DiffResult> = HashMap::new();
    for s in &chosen {
        for p in pages_of.get(&s.id).map(Vec::as_slice).unwrap_or_default() {
            let Some(d) = p.diff_id.and_then(|id| diffs.get(&id)) else { continue };
            let shown = super::diffs::shown_for(d, p.base_image.as_deref(), p.head_image.as_deref());
            if let Some(r) = shown.await.map_err(text)? {
                results.insert((s.id, p.position), r);
            }
        }
    }

    // Count the files first, so the answers while it builds can say how far it has got.
    let total: usize = chosen
        .iter()
        .flat_map(|s| pages_of.get(&s.id).map(Vec::as_slice).unwrap_or_default().iter().map(move |p| (s.id, p)))
        .map(|(id, p)| {
            page_files(p, p.diff_id.and_then(|d| diffs.get(&d)), results.get(&(id, p.position)), &filter).len()
        })
        .sum();
    let total = i32::try_from(total + 1).unwrap_or(i32::MAX);
    save_progress(download.id, 0, Some(total)).await;
    let mut saved = std::time::Instant::now();

    let parts = Parts::default();
    let mut writer = bundle::Writer::new(parts.clone()).map_err(text)?;
    let mut upload = store.start_multipart(key, "application/zstd").await.map_err(text)?;
    let mut sent: u64 = 0;
    let mut files = 0i32;
    let mut entries = Vec::new();
    let result: Result<(), String> = async {
        let mut layout = Layout::default();
        for s in &chosen {
            let mut dir = path_part(&s.name);
            if !s.platform.is_empty() {
                dir = format!("{dir}@{}", path_part(&s.platform));
            }
            let pages = pages_of.get(&s.id).map(Vec::as_slice).unwrap_or_default();
            let several = pages.len() > 1;
            // A single page's files go in the snapshot's directory; several pages each get one beneath it.
            let dir = layout.take(&dir, !several);
            let mut listed = Vec::new();
            for p in pages {
                let page_dir =
                    if several { layout.take(&format!("{dir}/page-{}", p.position + 1), true) } else { dir.clone() };
                let diff = p.diff_id.and_then(|id| diffs.get(&id));
                let result = results.get(&(s.id, p.position));
                let regions = result.map(|r| r.regions.as_slice()).unwrap_or_default();
                let mut written = Vec::new();
                for (side, sha) in page_files(p, diff, result, &filter) {
                    let mut bytes = store.get(sha).await.map_err(text)?;
                    if side == "regions" {
                        bytes = crate::mcp::images::crop_png(&bytes, regions).unwrap_or(bytes);
                    }
                    let path = format!("{page_dir}/{side}.{}", extension(&bytes));
                    writer.add(&path, &bytes).map_err(text)?;
                    files += 1;
                    written.push(path);
                    if saved.elapsed() >= PROGRESS_EVERY {
                        save_progress(download.id, files, Some(total)).await;
                        saved = std::time::Instant::now();
                    }
                    while let Some(part) = parts.take_part(PART_BYTES) {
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
                    "changed_fraction": result.map(|r| r.changed_fraction),
                    "regions": result.map(|r| &r.regions),
                    "masked": result.map(|r| &r.masked),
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
        // The manifest and the end of the archive can fill whole parts too: those first, then what's left
        while let Some(part) = parts.take_part(PART_BYTES).or_else(|| parts.rest()) {
            sent += part.len() as u64;
            if sent > MAX_BYTES {
                return Err(too_big());
            }
            upload.part(part).await.map_err(text)?;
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
    fn every_part_but_the_last_is_the_same_size() {
        use std::io::Write;
        // Files of uneven sizes written between takes, as the archive's are (sc-11797)
        let parts = Parts::default();
        let mut writer_parts = parts.clone();
        let mut sizes = Vec::new();
        for n in [7usize, 13, 4, 25, 9] {
            writer_parts.write_all(&vec![0u8; n]).unwrap();
            while let Some(p) = parts.take_part(10) {
                sizes.push(p.len());
            }
        }
        while let Some(p) = parts.take_part(10).or_else(|| parts.rest()) {
            sizes.push(p.len());
        }
        assert_eq!(sizes, [10, 10, 10, 10, 10, 8], "58 bytes in parts of 10");
    }

    #[test]
    fn path_parts_stay_inside_the_archive() {
        assert_eq!(path_part("v2/pdfjs/invoice page"), "v2/pdfjs/invoice page");
        assert_eq!(path_part("../../etc/passwd"), "_/_/etc/passwd");
        assert_eq!(path_part("/a//b:c"), "a/b_c");
    }

    #[test]
    fn names_that_become_the_same_path_get_their_own_directories() {
        let mut layout = Layout::default();
        let dirs: Vec<String> = ["a:b", "a?b", "a_b", "c"].iter().map(|n| layout.take(&path_part(n), true)).collect();
        assert_eq!(dirs, ["a_b", "a_b~2", "a_b~3", "c"]);
    }

    #[test]
    fn a_snapshot_named_like_another_snapshots_page_gets_its_own_directory() {
        // Page 2 of the two-page `x`, then a one-page snapshot named `x/page-2`.
        let mut layout = Layout::default();
        let x = layout.take("x", false);
        let pages: Vec<String> = (1..=2).map(|n| layout.take(&format!("{x}/page-{n}"), true)).collect();
        assert_eq!(pages, ["x/page-1", "x/page-2"]);
        assert_eq!(layout.take("x/page-2", true), "x/page-2~2");

        // The other way round: the one-page `x/page-2` first, then the two-page `x`.
        let mut layout = Layout::default();
        assert_eq!(layout.take("x/page-2", true), "x/page-2");
        let x = layout.take("x", false);
        let pages: Vec<String> = (1..=2).map(|n| layout.take(&format!("{x}/page-{n}"), true)).collect();
        assert_eq!(pages, ["x/page-1", "x/page-2~2"]);
    }

    #[test]
    fn a_snapshot_named_like_another_snapshots_file_gets_its_own_directory() {
        // `x`'s head image is `x/head.png`: a snapshot named `x/head.png` can't be a directory there.
        let mut layout = Layout::default();
        assert_eq!(layout.take("x", true), "x");
        assert_eq!(layout.take("x/head.png", true), "x/head.png~2");
        // And the other way round: once `x/head.png` is a directory, `x` can't hold a file of that name.
        let mut layout = Layout::default();
        assert_eq!(layout.take("x/head.png", true), "x/head.png");
        assert_eq!(layout.take("x", true), "x~2");
        // Directories that only share a parent are fine.
        assert_eq!(layout.take("x/other", true), "x/other");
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
