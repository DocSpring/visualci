//! Image snapshots in processing (`domain::processing`): fingerprints for images sent without one, and the
//! comparison's shortcut for an image whose file is its base's.

use std::collections::HashMap;

use laravel::db;

use super::compare::mark_failed;
use crate::models::Snapshot;
use crate::storage::BlobStore;

/// Image snapshots whose file is their base's own (the same blob): unchanged, with no pages kept and no environment
/// matched, whatever the settings, as [`super::compare::compare`] would find. They're written a few thousand to a
/// statement at the end rather than five statements each in turn: a second build of 3,959 screenshots, nearly all the
/// same files as the first, spent 143 s comparing (6 Dec 2026).
#[derive(Default)]
pub struct SameFile {
    rows: Vec<(i64, i64, Option<i64>)>,
}

impl SameFile {
    /// Take the snapshot if its file is its base's, with its base and baseline row; `false` leaves it to `compare`.
    pub fn take(&mut self, snapshot: &Snapshot, base: Option<&Snapshot>, baseline: Option<i64>) -> bool {
        let Some(base) = base else { return false };
        let same = snapshot.kind == "image"
            && base.kind == "image"
            && base.state != "failed"
            && snapshot.source_blob.is_some()
            && snapshot.source_blob == base.source_blob;
        if same {
            self.rows.push((snapshot.id, base.id, baseline));
        }
        same
    }

    /// Write what was taken: each snapshot unchanged against its base, its pages (from an earlier run) gone.
    ///
    /// # Errors
    /// On a database error.
    pub async fn write(&mut self) -> laravel::Result<()> {
        for chunk in std::mem::take(&mut self.rows).chunks(5_000) {
            let ids: Vec<i64> = chunk.iter().map(|(id, _, _)| *id).collect();
            db::query!("DELETE FROM snapshot_pages WHERE snapshot_id IN ({...ids})").delete().await?;
            let rows = serde_json::Value::Array(
                chunk
                    .iter()
                    .map(|(id, base, baseline)| serde_json::json!({ "id": id, "base": base, "baseline": baseline }))
                    .collect(),
            )
            .to_string();
            db::query!(
                "UPDATE snapshots s SET state = 'unchanged', base_snapshot_id = v.base, baseline_id = v.baseline, \
                   error = NULL, matched_environment = NULL, updated_at = now() \
                 FROM jsonb_to_recordset({rows}::jsonb) AS v(id bigint, base bigint, baseline bigint) WHERE s.id = v.id"
            )
            .update()
            .await?;
        }
        Ok(())
    }
}

/// Images sent without a fingerprint (sc-8999) take their blob's pixel fingerprint before anything compares them,
/// computed from the file (and kept on the blob, [`super::blobs::image_infos`]) where the blob has none yet: a new file,
/// or a re-encoded one with the same pixels, which stays its own blob under its own hash. Each file is decoded once,
/// outside any transaction, and the snapshots are updated in one statement. A file that isn't an image fails its
/// snapshots, as comparing it would.
///
/// # Errors
/// On a database or storage error.
pub(super) async fn fill_image_fingerprints(
    snapshots: &mut [Snapshot],
    missing: &[String],
    store: &BlobStore,
    concurrency: usize,
) -> laravel::Result<()> {
    let needs = |s: &Snapshot| {
        s.kind == "image"
            && s.source_fingerprint.is_empty()
            && !matches!(s.state.as_str(), "failed" | "removed")
            && s.source_blob.as_ref().is_some_and(|b| !missing.contains(b))
    };
    let mut shas: Vec<String> = snapshots.iter().filter(|s| needs(s)).filter_map(|s| s.source_blob.clone()).collect();
    if shas.is_empty() {
        return Ok(());
    }
    shas.sort_unstable();
    shas.dedup();
    let mut found: HashMap<String, Result<String, String>> = HashMap::new();
    let mut unread = Vec::new();
    for chunk in shas.chunks(10_000) {
        for blob in crate::models::Blob::query().filter(crate::models::Blob::sha256.is_in(chunk.to_vec())).get().await?
        {
            match blob.pixel_fingerprint.clone() {
                Some(fp) => {
                    found.insert(blob.sha256.clone(), Ok(fp));
                }
                None => unread.push(blob),
            }
        }
    }
    // New files are downloaded a few at a time and decoded off the runtime's threads (incident, 4 Dec 2026: one at a
    // time on the runtime, a new project's first build held the only worker for minutes).
    for (sha, info) in super::blobs::image_infos_at(unread, store, concurrency).await? {
        found.insert(sha, info.map(|(fp, _, _)| fp));
    }
    let mut rows: Vec<(i64, String)> = Vec::new();
    for snapshot in snapshots.iter_mut().filter(|s| needs(s)) {
        match snapshot.source_blob.as_ref().and_then(|b| found.get(b)) {
            Some(Ok(fp)) => {
                snapshot.source_fingerprint.clone_from(fp);
                rows.push((snapshot.id, fp.clone()));
            }
            Some(Err(e)) => mark_failed(snapshot, &format!("the image couldn't be read: {e}")).await?,
            None => mark_failed(snapshot, "the file was never uploaded").await?,
        }
    }
    for chunk in rows.chunks(10_000) {
        db::query!(
            "UPDATE snapshots s SET source_fingerprint = v.fingerprint, updated_at = now() \
             FROM (VALUES {...chunk(0, 1)}) AS v (id, fingerprint) WHERE s.id = v.id"
        )
        .update()
        .await?;
    }
    Ok(())
}
