//! Bulk downloads (sc-8869): a build's images as one tar.zst, for a close look at a big build on disk or for checks
//! of one's own. A worker builds the archive and streams it to the bucket in parts; it's handed out as a presigned URL.
//! A ready download of the same build and filter from the last hour is handed out again. Free: it's a read of what was
//! already compared.
//!
//! The archive holds `<name>[@<platform>][/page-<n>]/{base,head,diff,regions}.<ext>` (`regions` is the head cropped to
//! the changed regions) and `manifest.json`, which lists every snapshot with its state, pages, changed fraction,
//! regions, files and URL.

use std::sync::{Arc, Mutex};

use loco_rs::prelude::*;
use schemars::JsonSchema;
use sea_orm::{DbBackend, Statement};
use serde::{Deserialize, Serialize};
use serde_json::json;
use visualci_core::bundle;

pub use super::_entities::downloads::{self, ActiveModel, Entity, Model};
use super::{builds, snapshots};
use crate::blobstore::BlobStore;

impl ActiveModelBehavior for ActiveModel {}

/// The most an archive may hold, compressed. A bigger one stops with an error that suggests a narrower glob.
pub const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// How long a ready download is handed out again.
pub const REUSE_MINUTES: i64 = 60;
/// How long the archive stays in the bucket (the URL itself lasts an hour from each request).
pub const KEEP_HOURS: i64 = 24;
/// A download still building after this long has stopped (a worker restart): the next request starts another.
pub const STALE_MINUTES: i64 = 15;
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
    pub fn normalized(&self) -> std::result::Result<Self, String> {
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

impl Model {
    /// The download for this build and filter: a ready or building one from the last hour, or a new pending one
    /// (`true` when it's new and needs a worker).
    ///
    /// # Errors
    /// `Message` for a filter that isn't valid; on a database error.
    pub async fn request(db: &DatabaseConnection, build: &builds::Model, filter: &Filter) -> ModelResult<(Self, bool)> {
        let filter = filter.normalized().map_err(ModelError::Message)?;
        let key = filter.key();
        let recent = Entity::find()
            .from_raw_sql(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT * FROM downloads WHERE build_id = $1 AND filter_key = $2 AND ( \
                   (state = 'ready' AND ready_at > now() - make_interval(mins => $3)) \
                   OR (state IN ('pending', 'building') AND updated_at > now() - make_interval(mins => $4))) \
                 ORDER BY created_at DESC LIMIT 1",
                [build.id.into(), key.clone().into(), (REUSE_MINUTES as i32).into(), (STALE_MINUTES as i32).into()],
            ))
            .one(db)
            .await?;
        if let Some(d) = recent {
            return Ok((d, false));
        }
        let created = ActiveModel {
            pid: Set(Uuid::new_v4()),
            build_id: Set(build.id),
            filter: Set(serde_json::to_value(&filter).unwrap_or_default()),
            filter_key: Set(key),
            state: Set("pending".to_string()),
            ..Default::default()
        }
        .insert(db)
        .await?;
        Ok((created, true))
    }

    /// # Errors
    /// `EntityNotFound`.
    pub async fn find_by_pid(db: &DatabaseConnection, pid: Uuid) -> ModelResult<Self> {
        Entity::find().filter(downloads::Column::Pid.eq(pid)).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// What the API, MCP and the web app show: its state, and when it's ready the URL (an hour), files, size and the
    /// manifest's summary.
    pub fn to_json(&self, store: &BlobStore) -> serde_json::Value {
        let url = (self.state == "ready").then(|| self.object_key.as_deref().map(|k| store.object_url(k))).flatten();
        json!({
            "id": self.pid,
            "state": self.state,
            "filter": self.filter,
            "url": url,
            "files": self.files,
            "bytes": self.bytes,
            "summary": self.summary,
            "error": self.error,
        })
    }

    async fn set(self, db: &DatabaseConnection, f: impl FnOnce(&mut ActiveModel)) -> ModelResult<Self> {
        let mut active = self.into_active_model();
        f(&mut active);
        active.updated_at = Set(chrono::Utc::now().into());
        Ok(active.update(db).await?)
    }

    /// Build the archive and upload it. The download ends `ready`, or `failed` with the reason.
    ///
    /// # Errors
    /// On a database error (a failed build of the archive is recorded on the download, not returned).
    pub async fn build(self, db: &DatabaseConnection, store: &BlobStore) -> ModelResult<Self> {
        if self.state != "pending" {
            return Ok(self);
        }
        let download = self.set(db, |a| a.state = Set("building".to_string())).await?;
        let key = format!("downloads/{}.tar.zst", download.pid);
        match write_archive(db, store, &download, &key).await {
            Ok((files, bytes, summary)) => {
                download
                    .set(db, |a| {
                        a.state = Set("ready".to_string());
                        a.object_key = Set(Some(key));
                        a.files = Set(files);
                        a.bytes = Set(i64::try_from(bytes).unwrap_or(i64::MAX));
                        a.summary = Set(summary);
                        a.ready_at = Set(Some(chrono::Utc::now().into()));
                    })
                    .await
            }
            Err(e) => {
                tracing::warn!(download = %download.pid, error = %e, "building a download failed");
                download
                    .set(db, |a| {
                        a.state = Set("failed".to_string());
                        a.error = Set(Some(e));
                    })
                    .await
            }
        }
    }

    /// Delete downloads older than [`KEEP_HOURS`] and their archives (retention:prune runs it daily). Returns how
    /// many it deleted.
    ///
    /// # Errors
    /// On a database error. An archive the store can't delete is logged and left for the next run.
    pub async fn prune(db: &DatabaseConnection, store: Option<&BlobStore>) -> ModelResult<u64> {
        let old = Entity::find()
            .from_raw_sql(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT * FROM downloads WHERE created_at < now() - make_interval(hours => $1)",
                [(KEEP_HOURS as i32).into()],
            ))
            .all(db)
            .await?;
        let mut deleted = 0;
        for d in old {
            if let (Some(store), Some(key)) = (store, d.object_key.as_deref())
                && let Err(e) = store.delete_object(key).await
            {
                tracing::warn!(key, error = %e, "deleting an old download failed");
                continue;
            }
            Entity::delete_by_id(d.id).exec(db).await?;
            deleted += 1;
        }
        Ok(deleted)
    }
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

/// Write the archive to the bucket. Returns its files, its compressed size and the manifest's summary.
async fn write_archive(
    db: &DatabaseConnection,
    store: &BlobStore,
    download: &Model,
    key: &str,
) -> std::result::Result<(i32, u64, serde_json::Value), String> {
    let filter: Filter = serde_json::from_value(download.filter.clone()).map_err(|e| e.to_string())?;
    let build = builds::Model::find_by_id(db, download.build_id).await.map_err(|e| e.to_string())?;
    let glob = filter
        .glob
        .as_deref()
        .map(|g| globset::Glob::new(g).map(|g| g.compile_matcher()))
        .transpose()
        .map_err(|e| e.to_string())?;
    let state = filter.state.clone().unwrap_or_else(|| "changed".to_string());
    let chosen: Vec<snapshots::Model> = snapshots::Model::for_build(db, build.id)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|s| s.platform != snapshots::CONFIG_PLATFORM && s.kind != "text")
        .filter(|s| state == "all" || s.state == state)
        .filter(|s| glob.as_ref().is_none_or(|g| g.is_match(&s.name)))
        .collect();

    let parts = Parts::default();
    let mut writer = bundle::Writer::new(parts.clone()).map_err(|e| e.to_string())?;
    let mut upload = store.start_multipart(key, "application/zstd").await.map_err(|e| e.to_string())?;
    let mut sent: u64 = 0;
    let mut files = 0i32;
    let mut entries = Vec::new();
    let result: std::result::Result<(), String> = async {
        for s in &chosen {
            let detail = s.review_detail(db, store, 0).await.map_err(|e| e.to_string())?;
            let mut dir = path_part(&s.name);
            if !s.platform.is_empty() {
                dir = format!("{dir}@{}", path_part(&s.platform));
            }
            let several = detail.pages.len() > 1;
            let mut pages = Vec::new();
            for p in &detail.pages {
                let page_dir = if several { format!("{dir}/page-{}", p.position + 1) } else { dir.clone() };
                let mut written = Vec::new();
                for side in SIDES {
                    if !filter.wants(side) {
                        continue;
                    }
                    let sha = match *side {
                        "base" => p.base_image.as_deref(),
                        "head" | "regions" => p.head_image.as_deref(),
                        _ => p.overlay_image.as_deref(),
                    };
                    let Some(sha) = sha else { continue };
                    let regions = p.diff.as_ref().map(|d| d.regions.as_slice()).unwrap_or_default();
                    if *side == "regions" && regions.is_empty() {
                        continue;
                    }
                    let mut bytes = store.get(sha).await.map_err(|e| e.to_string())?;
                    if *side == "regions" {
                        bytes = crate::mcp_images::crop_png(&bytes, regions).unwrap_or(bytes);
                    }
                    let path = format!("{page_dir}/{side}.{}", extension(&bytes));
                    writer.add(&path, &bytes).map_err(|e| e.to_string())?;
                    files += 1;
                    written.push(path);
                    if let Some(part) = parts.take(PART_BYTES) {
                        sent += part.len() as u64;
                        if sent > MAX_BYTES {
                            return Err(too_big());
                        }
                        upload.part(part).await.map_err(|e| e.to_string())?;
                    }
                }
                pages.push(json!({
                    "position": p.position,
                    "state": p.state,
                    "changed_fraction": p.diff.as_ref().map(|d| d.changed_fraction),
                    "regions": p.diff.as_ref().map(|d| &d.regions),
                    "files": written,
                }));
            }
            entries.push(json!({
                "name": s.name,
                "platform": s.platform,
                "state": s.state,
                "path": dir,
                "pages": pages,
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
        writer
            .add(bundle::MANIFEST, &serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
        if let Some(last) = parts.take(0) {
            sent += last.len() as u64;
            if sent > MAX_BYTES {
                return Err(too_big());
            }
            upload.part(last).await.map_err(|e| e.to_string())?;
        }
        Ok::<_, String>(())
    }
    .await;
    if let Err(e) = finished {
        upload.abort().await;
        return Err(e);
    }
    upload.complete().await.map_err(|e| e.to_string())?;
    Ok((files + 1, sent, summary))
}

fn too_big() -> String {
    format!(
        "The archive would be larger than {} GB: download part of the build with a narrower glob (like `v2/**`) or \
         fewer sides",
        MAX_BYTES / (1024 * 1024 * 1024)
    )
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
