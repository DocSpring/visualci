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

/// Snapshots compared at once, so a build whose files mostly changed isn't one storage round trip after another: a
/// build of 3,957 screenshots, 2,574 of them changed, compared about 1.8 a second, each waiting on its two downloads
/// and its overlay's upload (mantine #7, 6 Dec 2026: 36 minutes, at a fifteenth of a CPU). Each holds a database
/// connection at times: with the run's own queries and its lock's renewal, this leaves room in a pool of 10.
pub const COMPARES_AT_ONCE: usize = 6;
/// The most a run's comparisons hold at once: each holds both files and its overlay (both counted twice, for the
/// overlay), and the two images' decoded pixels when they're small enough to decode whole
/// ([`visualci_core::diff::decodes_whole`]); one larger than this is compared alone. Larger images stream their rows
/// (`tests/compare_memory.rs`: a 1280 x 12000 page, 58 MiB decoded, peaks near 1 MiB beside its files).
pub const COMPARE_BUDGET_BYTES: u64 = 96 * 1024 * 1024;
/// The budget is counted in KiB, a semaphore's permits being a `u32`.
const BUDGET_KIB: u32 = (COMPARE_BUDGET_BYTES / 1024) as u32;
/// What a document's comparison is counted as: its pages are compared one after another, each a rendered page, which
/// is decoded whole when it's small enough.
const DOCUMENT_KIB: u32 = 8 * 1024 + (2 * visualci_core::diff::IN_MEMORY_BYTES / 1024) as u32;

type Key = (String, String);

/// An image file: its bytes, and its width and height in pixels when known.
#[derive(Clone, Copy, Debug, Default)]
pub struct File {
    pub bytes: i64,
    pub size: Option<(i32, i32)>,
}

/// What comparing a snapshot of this kind holds, in KiB of the budget: its file and its base's, and their decoded
/// pixels when the diff decodes them whole (assumed, for an image of unknown size).
pub fn cost_of(kind: &str, head: File, base: File) -> u32 {
    if kind == "document" {
        return DOCUMENT_KIB;
    }
    let pixels = |f: File| -> Option<(u32, u32)> {
        f.size.and_then(|(w, h)| Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?)))
    };
    let whole = |p: Option<(u32, u32)>| p.is_none_or(|(w, h)| visualci_core::diff::decodes_whole(w, h));
    let decoded = |p: Option<(u32, u32)>| {
        p.map_or(visualci_core::diff::IN_MEMORY_BYTES, |(w, h)| u64::from(w) * u64::from(h) * 4)
    };
    let (hp, bp) = (pixels(head), pixels(base));
    let held = if whole(hp) && whole(bp) { decoded(hp) + decoded(bp) } else { 0 };
    let bytes =
        u64::try_from(head.bytes.saturating_add(base.bytes)).unwrap_or(0).saturating_mul(2).saturating_add(held);
    u32::try_from(bytes.div_ceil(1024)).unwrap_or(u32::MAX).clamp(1, BUDGET_KIB)
}

/// Comparisons running at once ([`COMPARES_AT_ONCE`], within [`COMPARE_BUDGET_BYTES`]), each writing its own results.
pub(super) struct Running<'a> {
    budget: std::sync::Arc<tokio::sync::Semaphore>,
    running: futures_util::stream::FuturesUnordered<futures_util::future::BoxFuture<'a, laravel::Result<()>>>,
    sizes: HashMap<String, File>,
}

impl<'a> Running<'a> {
    /// Ready to compare these snapshots with their bases: reads their files' sizes (a document's pages are renders).
    ///
    /// # Errors
    /// On a database error.
    pub async fn new(snapshots: &[Snapshot], bases: &HashMap<Key, Snapshot>) -> laravel::Result<Self> {
        let shas: Vec<String> = snapshots
            .iter()
            .chain(bases.values())
            .filter(|s| s.kind != "document")
            .filter_map(|s| s.source_blob.clone())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        let mut sizes = HashMap::new();
        for chunk in shas.chunks(10_000) {
            let chunk = serde_json::to_value(chunk).unwrap_or_default();
            let rows = db::query!(
                "SELECT sha256, size, width, height FROM blobs \
                 WHERE sha256 IN (SELECT jsonb_array_elements_text({chunk}::jsonb))"
            )
            .select()
            .await?;
            for row in rows {
                let (width, height): (Option<i32>, Option<i32>) = (row.try_get("width")?, row.try_get("height")?);
                let file = File { bytes: row.try_get("size")?, size: width.zip(height) };
                sizes.insert(row.try_get("sha256")?, file);
            }
        }
        Ok(Self {
            budget: std::sync::Arc::new(tokio::sync::Semaphore::new(BUDGET_KIB as usize)),
            running: futures_util::stream::FuturesUnordered::new(),
            sizes,
        })
    }

    /// What comparing `snapshot` with `base` holds, in KiB of the budget.
    pub fn cost(&self, snapshot: &Snapshot, base: Option<&Snapshot>) -> u32 {
        let file =
            |s: &Snapshot| s.source_blob.as_ref().and_then(|sha| self.sizes.get(sha)).copied().unwrap_or_default();
        cost_of(&snapshot.kind, file(snapshot), base.map_or_else(File::default, file))
    }

    /// Start a comparison (`work`) that holds `cost` ([`Self::cost`]), once there's room: the comparisons running
    /// meanwhile go on.
    ///
    /// # Errors
    /// A comparison's own error (a database error: a comparison that fails marks its snapshot failed).
    pub async fn start(
        &mut self,
        cost: u32,
        work: futures_util::future::BoxFuture<'a, laravel::Result<()>>,
    ) -> laravel::Result<()> {
        use futures_util::StreamExt;
        let share = loop {
            if self.running.len() >= COMPARES_AT_ONCE {
                if let Some(done) = self.running.next().await {
                    done?;
                }
                continue;
            }
            tokio::select! {
                share = self.budget.clone().acquire_many_owned(cost) => {
                    break share.map_err(|e| laravel::Error::msg(e.to_string()))?;
                }
                Some(done) = self.running.next(), if !self.running.is_empty() => done?,
            }
        };
        self.running.push(Box::pin(async move {
            let done = work.await;
            drop(share);
            done
        }));
        Ok(())
    }

    /// Wait for every comparison started to finish.
    ///
    /// # Errors
    /// The first comparison's error.
    pub async fn finish(&mut self) -> laravel::Result<()> {
        use futures_util::StreamExt;
        while let Some(done) = self.running.next().await {
            done?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    fn running<'a>() -> Running<'a> {
        Running {
            budget: Arc::new(tokio::sync::Semaphore::new(BUDGET_KIB as usize)),
            running: futures_util::stream::FuturesUnordered::new(),
            sizes: HashMap::new(),
        }
    }

    /// Start comparisons of these costs that each take `delay`, returning the most that ran at once.
    async fn most_at_once(costs: &[u32], delay: Duration) -> usize {
        let (now, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut r = running();
        for cost in costs {
            let (now, most) = (now.clone(), most.clone());
            r.start(
                *cost,
                Box::pin(async move {
                    most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                    tokio::time::sleep(delay).await;
                    now.fetch_sub(1, Ordering::SeqCst);
                    Ok(())
                }),
            )
            .await
            .unwrap();
        }
        r.finish().await.unwrap();
        assert_eq!(now.load(Ordering::SeqCst), 0, "every comparison finished");
        most.load(Ordering::SeqCst)
    }

    #[tokio::test]
    async fn comparisons_run_several_at_once_within_their_count_and_budget() {
        // Small files: as many at once as allowed.
        assert_eq!(most_at_once(&[64; 30], Duration::from_millis(20)).await, COMPARES_AT_ONCE);
        // Files of a third of the budget: three at once; one as large as the budget runs alone.
        let third = BUDGET_KIB / 3;
        assert_eq!(most_at_once(&[third; 9], Duration::from_millis(20)).await, 3);
        assert_eq!(most_at_once(&[BUDGET_KIB, BUDGET_KIB, BUDGET_KIB], Duration::from_millis(20)).await, 1);
    }

    #[tokio::test]
    async fn a_comparisons_error_stops_the_rest() {
        let mut r = running();
        r.start(1, Box::pin(async { Err(laravel::Error::msg("the database went away")) })).await.unwrap();
        let mut failed = None;
        for _ in 0..COMPARES_AT_ONCE * 2 {
            let started = r.start(
                1,
                Box::pin(async {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    Ok(())
                }),
            );
            if let Err(e) = started.await {
                failed = Some(e);
                break;
            }
        }
        let failed = match failed {
            Some(e) => e,
            None => r.finish().await.unwrap_err(),
        };
        assert!(failed.to_string().contains("the database went away"), "{failed}");
    }

    #[test]
    fn a_comparison_costs_both_files_twice_its_decoded_pixels_and_a_document_a_fixed_share() {
        const MIB: i64 = 1024 * 1024;
        let file = |bytes, w, h| File { bytes, size: Some((w, h)) };
        // Too large to decode whole: both files twice
        assert_eq!(cost_of("image", file(3 * MIB, 2880, 4000), file(MIB, 2880, 4000)), 8 * 1024);
        // Decoded whole: their pixels too (1000 x 1000 is 3.8 MiB of RGBA)
        let held = (8 * 1024 * 1024 + 2 * 1000 * 1000 * 4_u32).div_ceil(1024);
        assert_eq!(cost_of("image", file(3 * MIB, 1000, 1000), file(MIB, 1000, 1000)), held);
        let unknown = 2 * u32::try_from(visualci_core::diff::IN_MEMORY_BYTES / 1024).unwrap();
        assert_eq!(cost_of("image", File::default(), File::default()), unknown, "unknown sizes count as decoded whole");
        assert_eq!(
            cost_of("image", file(200 * MIB, 9000, 9000), File::default()),
            BUDGET_KIB,
            "a file over the budget holds all of it"
        );
        assert_eq!(cost_of("document", File::default(), File::default()), DOCUMENT_KIB);
    }
}
