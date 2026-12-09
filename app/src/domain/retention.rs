//! Retention: deleting the images (and PDFs, render rows and page texts) that nothing needs any more. Build, snapshot,
//! page and diff rows stay, so history, counts and diff regions remain; their images show as expired. See "Retention
//! and garbage collection" in docs/design-storage.md.
//!
//! Kept:
//! - everything a build from the retention window (90 days) uses, plus its base build's,
//! - builds still receiving or processing,
//! - the newest completed CI build of each project and build name on the default branch,
//! - every build a kept build reads groups from (`build_groups.source_build_id`): their rows are the kept build's
//!   unchanged snapshots,
//! - every current baseline: the newest baseline row per snapshot name on the default branch, on each branch with a
//!   build in the window, and on each branch a pull request has targeted (a build's `base_branch`, such as a release
//!   branch), however long ago: the next pull request into it compares with those, not an older build or the
//!   default branch's. A feature branch's baselines go 90 days after its last build,
//! - the snapshots those builds compared against (`base_snapshot_id`),
//! - renders those snapshots use, and any render made in the window or not finished,
//! - variants' images, gallery thumbnails (`domain::gallery_thumbs` deletes those), and any blob created in the window (an upload a build hasn't claimed yet),
//! - page texts any page row or remaining render names, and any text from the last 24 hours (a comparison in flight).
//!
//! A build that registers snapshots while a prune runs isn't in its keep sets, so the prune leaves alone what any
//! snapshot touched in the last day names, and the images and texts of a render reused in the last day. A blob is
//! marked before its object goes, and registering it again clears the mark ([`prune`] has the steps).
//!
//! Ignored-change fingerprints are rows, not blobs, and are never deleted. Neither are build, snapshot or page rows: a
//! build other builds read groups from keeps its rows (deleting them would cascade, drop baselines and leave every
//! reader's groups empty), and its images too while any kept build reads from it. [`empty_groups`] is the nightly check
//! that no group lost its rows.

use laravel::db;

use crate::storage::BlobStore;

/// How long a build's images are kept once nothing else needs them.
pub const RETENTION_DAYS: i32 = 90;
/// How old an unreferenced text must be before it's deleted.
pub const TEXT_GRACE_HOURS: i32 = 24;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub renders: u64,
    pub blobs: u64,
    pub bytes: i64,
    pub texts: u64,
    /// Blob objects the store didn't delete (they stay as orphans; the rows are gone).
    pub store_errors: u64,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[allow(clippy::cast_precision_loss)]
        let mb = self.bytes as f64 / 1_000_000.0;
        write!(
            f,
            "{} renders, {} blobs ({mb:.1} MB), {} texts{}",
            self.renders,
            self.blobs,
            self.texts,
            if self.store_errors > 0 { format!(", {} store deletes failed", self.store_errors) } else { String::new() }
        )
    }
}

/// Build the keep sets, as temporary tables dropped at the end of the transaction.
async fn keep_sets(days: i32) -> laravel::Result<()> {
    // Left over when the caller's transaction is still open (a run inside a test's, or a dry run before a real one).
    db::query!("DROP TABLE IF EXISTS keep_builds, keep_snapshots, keep_renders, keep_blobs, keep_texts")
        .statement()
        .await?;
    db::query!("CREATE TEMP TABLE keep_builds (id BIGINT PRIMARY KEY) ON COMMIT DROP").statement().await?;
    db::query!(
        "INSERT INTO keep_builds \
         SELECT id FROM builds \
         WHERE COALESCE(completed_at, created_at) > now() - make_interval(days => {days}) \
           OR state IN ('receiving', 'processing') \
         UNION \
         SELECT id FROM ( \
           SELECT DISTINCT ON (b.project_id, b.name) b.id FROM builds b JOIN projects p ON p.id = b.project_id \
           WHERE b.branch = p.default_branch AND b.mode = 'ci' AND b.state = 'completed' \
           ORDER BY b.project_id, b.name, b.id DESC \
         ) newest \
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;
    db::query!(
        "INSERT INTO keep_builds \
         SELECT b.base_build_id FROM builds b JOIN keep_builds k ON k.id = b.id WHERE b.base_build_id IS NOT NULL \
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;
    // The builds that hold the kept builds' sourced groups (one hop: a source is always a holder), base builds'
    // included. Before snapshots, renders and blobs are kept from the set.
    db::query!(
        "INSERT INTO keep_builds \
         SELECT DISTINCT g.source_build_id FROM build_groups g JOIN keep_builds k ON k.id = g.build_id \
         WHERE g.source_build_id IS NOT NULL \
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;

    db::query!("CREATE TEMP TABLE keep_snapshots (id BIGINT PRIMARY KEY) ON COMMIT DROP").statement().await?;
    db::query!("INSERT INTO keep_snapshots SELECT s.id FROM snapshots s JOIN keep_builds k ON k.id = s.build_id")
        .statement()
        .await?;
    db::query!(
        "INSERT INTO keep_snapshots \
         SELECT snapshot_id FROM ( \
           SELECT DISTINCT ON (bl.project_id, bl.build_name, bl.name, bl.platform, bl.environment, bl.branch) \
             bl.snapshot_id \
           FROM baselines bl JOIN projects p ON p.id = bl.project_id \
           WHERE bl.branch = p.default_branch OR EXISTS ( \
             SELECT 1 FROM builds b WHERE b.project_id = bl.project_id AND b.branch = bl.branch \
               AND b.created_at > now() - make_interval(days => {days})) \
             OR (bl.project_id, bl.branch) IN (SELECT DISTINCT project_id, base_branch FROM builds \
               WHERE base_branch IS NOT NULL) \
           ORDER BY bl.project_id, bl.build_name, bl.name, bl.platform, bl.environment, bl.branch, bl.id DESC \
         ) current WHERE snapshot_id IS NOT NULL \
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;
    db::query!(
        "INSERT INTO keep_snapshots \
         SELECT s.base_snapshot_id FROM snapshots s JOIN keep_snapshots k ON k.id = s.id \
         WHERE s.base_snapshot_id IS NOT NULL \
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;

    db::query!("CREATE TEMP TABLE keep_renders (id BIGINT PRIMARY KEY) ON COMMIT DROP").statement().await?;
    db::query!(
        "INSERT INTO keep_renders \
         SELECT s.render_id FROM snapshots s JOIN keep_snapshots k ON k.id = s.id WHERE s.render_id IS NOT NULL \
         UNION \
         SELECT id FROM renders WHERE created_at > now() - make_interval(days => {days}) OR state <> 'done' \
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;

    db::query!("CREATE TEMP TABLE keep_blobs (sha256 TEXT PRIMARY KEY) ON COMMIT DROP").statement().await?;
    db::query!(
        "INSERT INTO keep_blobs \
         SELECT sha256 FROM blobs WHERE created_at > now() - make_interval(days => {days}) \
         UNION SELECT image FROM variants \
         UNION SELECT d.head_image FROM ignored_changes ic JOIN diffs d ON d.id = ic.diff_id \
         UNION SELECT thumb_sha256 FROM gallery_thumbnails WHERE thumb_sha256 IS NOT NULL \
         UNION SELECT sha256 FROM gallery_version_items \
         UNION SELECT thumb_sha256 FROM gallery_version_items WHERE thumb_sha256 IS NOT NULL \
         UNION SELECT s.source_blob FROM snapshots s JOIN keep_snapshots k ON k.id = s.id \
           WHERE s.source_blob IS NOT NULL \
         UNION SELECT p.head_image FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id \
           WHERE p.head_image IS NOT NULL \
         UNION SELECT p.base_image FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id \
           WHERE p.base_image IS NOT NULL \
         UNION SELECT d.overlay_blob FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id \
           JOIN diffs d ON d.id = p.diff_id WHERE d.overlay_blob IS NOT NULL \
         UNION SELECT jsonb_array_elements_text(d.comment_images->'shas') FROM snapshot_pages p \
           JOIN keep_snapshots k ON k.id = p.snapshot_id JOIN diffs d ON d.id = p.diff_id \
           WHERE d.comment_images IS NOT NULL \
         UNION SELECT r.source_blob FROM renders r JOIN keep_renders k ON k.id = r.id \
         UNION SELECT pg->>'image' FROM renders r JOIN keep_renders k ON k.id = r.id, jsonb_array_elements(r.pages) pg \
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;
    Ok(())
}

/// The texts still named after the renders go: every page row's, and every kept render's pages'. A temporary table, so
/// each source is scanned once rather than once per text.
async fn keep_texts() -> laravel::Result<()> {
    db::query!("CREATE TEMP TABLE keep_texts (sha256 TEXT PRIMARY KEY) ON COMMIT DROP").statement().await?;
    db::query!(
        "INSERT INTO keep_texts \
         SELECT head_text_sha FROM snapshot_pages WHERE head_text_sha IS NOT NULL \
         UNION SELECT base_text_sha FROM snapshot_pages WHERE base_text_sha IS NOT NULL \
         UNION SELECT pg->>'text_sha' FROM renders r JOIN keep_renders k ON k.id = r.id, \
           jsonb_array_elements(r.pages) pg WHERE pg->>'text_sha' IS NOT NULL \
         UNION SELECT pg->>'layout_sha' FROM renders r JOIN keep_renders k ON k.id = r.id, \
           jsonb_array_elements(r.pages) pg WHERE pg->>'layout_sha' IS NOT NULL \
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;
    Ok(())
}

/// How many renders, texts or blobs one transaction deletes.
pub const BATCH: usize = 1000;

/// What a prune may delete, found in one pass over the keep sets.
struct Candidates {
    renders: Vec<i64>,
    texts: Vec<String>,
    blobs: Vec<(String, i64)>,
}

/// Find what nothing keeps, in one read-only transaction (the keep sets are its temporary tables).
async fn candidates(days: i32) -> laravel::Result<Candidates> {
    let grace = TEXT_GRACE_HOURS;
    db::transaction(async |_| {
        keep_sets(days).await?;
        keep_texts().await?;
        let renders = db::query!(
            "SELECT id FROM renders WHERE NOT EXISTS (SELECT 1 FROM keep_renders k WHERE k.id = renders.id) ORDER BY id"
        )
        .select()
        .await?
        .iter()
        .filter_map(|r| r.try_get::<i64>("id").ok())
        .collect();
        let texts = db::query!(
            "SELECT sha256 FROM texts WHERE created_at < now() - make_interval(hours => {grace}) \
               AND NOT EXISTS (SELECT 1 FROM keep_texts k WHERE k.sha256 = texts.sha256) ORDER BY sha256"
        )
        .select()
        .await?
        .iter()
        .filter_map(|r| r.try_get::<String>("sha256").ok())
        .collect();
        let blobs = db::query!(
            "SELECT sha256, size FROM blobs WHERE NOT EXISTS (SELECT 1 FROM keep_blobs k WHERE k.sha256 = blobs.sha256) \
             ORDER BY sha256"
        )
        .select()
        .await?
        .iter()
        .filter_map(|r| Some((r.try_get::<String>("sha256").ok()?, r.try_get::<i64>("size").ok()?)))
        .collect();
        // Gone with the transaction anyway, unless the caller's is still open (a test's).
        db::query!("DROP TABLE IF EXISTS keep_builds, keep_snapshots, keep_renders, keep_blobs, keep_texts")
            .statement()
            .await?;
        Ok(Candidates { renders, texts, blobs })
    })
    .await
}

/// Delete what nothing needs, a batch of [`BATCH`] at a time, each batch in its own transaction, so a large prune never
/// holds locks across the whole database. The candidates come from one pass over the keep sets; each batch checks
/// again what may have changed since (a build registering now isn't in the keep sets):
///
/// - a render goes only once no snapshot names it, and its snapshots' links go only when they're over a day old;
/// - a text goes only while it's over a day old (storing it again renews that) and no render reused in the last day
///   names it;
/// - an overlay goes only when its diff wasn't reused in the last day;
/// - a blob is marked `deleting` (rows locked, skipping any a registration holds) unless something registered it in the
///   last day or anything names it, then its object is deleted and the row with it, under the row's lock, only while
///   it's still marked and still unnamed. Registering the hash clears the mark and has the file uploaded again
///   ([`super::blobs::register`]), so a build reusing the file keeps it. Marks left over (a skipped row, a store that
///   refused) are cleared at the end of the batch, and any from a run that stopped are cleared at the start: no mark
///   outlives its run.
///
/// With `dry_run`, only count.
///
/// # Errors
/// On a database error. A failed store delete is counted in the report, not returned: the blob stays, and the next
/// prune tries again.
pub async fn prune(store: Option<&BlobStore>, days: i32, dry_run: bool) -> laravel::Result<Report> {
    let grace = TEXT_GRACE_HOURS;
    // Marks a run that stopped part way left behind (prunes never overlap: the schedule runs one at a time).
    if !dry_run {
        db::query!("UPDATE blobs SET deleting = false WHERE deleting").update().await?;
    }
    let found = candidates(days).await?;
    let mut report = Report::default();
    if dry_run {
        report.renders = found.renders.len() as u64;
        report.texts = found.texts.len() as u64;
        report.blobs = found.blobs.len() as u64;
        report.bytes = found.blobs.iter().map(|(_, size)| size).sum();
        return Ok(report);
    }

    for chunk in found.renders.chunks(BATCH) {
        let ids = chunk.to_vec();
        report.renders += db::transaction(async |_| {
            db::query!(
                "UPDATE snapshots SET render_id = NULL \
                 WHERE render_id IN ({...ids}) AND updated_at < now() - make_interval(hours => {grace})"
            )
            .update()
            .await?;
            db::query!(
                "DELETE FROM renders WHERE id IN ({...ids}) \
                   AND (used_at IS NULL OR used_at < now() - make_interval(hours => {grace})) \
                   AND NOT EXISTS (SELECT 1 FROM snapshots s WHERE s.render_id = renders.id)"
            )
            .delete()
            .await
        })
        .await?;
    }

    for chunk in found.texts.chunks(BATCH) {
        let shas = chunk.to_vec();
        report.texts += db::query!(
            "DELETE FROM texts WHERE sha256 IN ({...shas}) AND created_at < now() - make_interval(hours => {grace}) \
               AND NOT EXISTS (SELECT 1 FROM renders r, jsonb_array_elements(r.pages) pg \
                 WHERE r.used_at >= now() - make_interval(hours => {grace}) AND pg->>'text_sha' = texts.sha256)"
        )
        .delete()
        .await?;
    }

    for chunk in found.blobs.chunks(BATCH) {
        let shas: Vec<String> = chunk.iter().map(|(s, _)| s.clone()).collect();
        let marked: Vec<(String, i64)> = db::transaction(async |_| {
            db::query!(
                "UPDATE snapshots SET source_blob = NULL \
                 WHERE source_blob IN ({...shas}) AND updated_at < now() - make_interval(hours => {grace})"
            )
            .update()
            .await?;
            db::query!(
                "UPDATE diffs SET overlay_blob = NULL \
                 WHERE overlay_blob IN ({...shas}) AND (used_at IS NULL OR used_at < now() - make_interval(hours => {grace}))"
            )
            .update()
            .await?;
            let rows = db::query!(
                "UPDATE blobs SET deleting = true, updated_at = now() WHERE sha256 IN ( \
                   SELECT b.sha256 FROM blobs b WHERE b.sha256 IN ({...shas}) \
                     AND b.updated_at < now() - make_interval(hours => {grace}) \
                     AND NOT EXISTS (SELECT 1 FROM snapshots s WHERE s.source_blob = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM diffs d WHERE d.overlay_blob = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM renders r WHERE r.source_blob = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM gallery_thumbnails t WHERE t.thumb_sha256 = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM gallery_version_items v WHERE v.sha256 = b.sha256 OR v.thumb_sha256 = b.sha256) \
                     AND NOT EXISTS (SELECT 1 FROM renders r, jsonb_array_elements(r.pages) pg \
                       WHERE r.used_at >= now() - make_interval(hours => {grace}) AND pg->>'image' = b.sha256) \
                   FOR UPDATE SKIP LOCKED) \
                 RETURNING sha256, size"
            )
            .select()
            .await?;
            Ok(rows
                .iter()
                .filter_map(|r| Some((r.try_get::<String>("sha256").ok()?, r.try_get::<i64>("size").ok()?)))
                .collect())
        })
        .await?;
        for (sha256, size) in &marked {
            match delete_marked(store, sha256).await? {
                Deleted::Yes => {
                    report.blobs += 1;
                    report.bytes += size;
                }
                Deleted::KeptForNow => {}
                Deleted::StoreFailed => report.store_errors += 1,
            }
        }
        // No mark outlives its run: what wasn't deleted (named again, locked by a registration, or the store refused)
        // is a blob like any other again. Waits for a registration holding a row.
        let left: Vec<String> = marked.into_iter().map(|(s, _)| s).collect();
        for chunk in left.chunks(BATCH) {
            let chunk = chunk.to_vec();
            db::query!("UPDATE blobs SET deleting = false WHERE sha256 IN ({...chunk}) AND deleting").update().await?;
        }
    }
    Ok(report)
}

pub(crate) enum Deleted {
    Yes,
    /// Registered again since it was marked, or a registration holds its row: it stays.
    KeptForNow,
    /// The store refused: it stays marked.
    StoreFailed,
}

/// Delete a marked blob's object and then its row, holding the row's lock throughout, and only while it's still
/// marked. A registration of the same hash waits for the lock and then inserts a fresh row (to be uploaded again), or,
/// when it came first, has cleared the mark and this leaves it alone.
pub(crate) async fn delete_marked(store: Option<&BlobStore>, sha256: &str) -> laravel::Result<Deleted> {
    db::transaction(async |_| {
        let locked: Option<String> =
            db::query!("SELECT sha256 FROM blobs WHERE sha256 = {sha256} AND deleting FOR UPDATE SKIP LOCKED")
                .scalar()
                .await?;
        if locked.is_none() {
            return Ok(Deleted::KeptForNow);
        }
        // Named since it was marked (a snapshot or diff committed after a registration that found it uploaded, or a page
        // image of a render reused since): it stays.
        let named: Option<i64> = db::query!(
            "SELECT 1::BIGINT WHERE EXISTS (SELECT 1 FROM snapshots WHERE source_blob = {sha256}) \
               OR EXISTS (SELECT 1 FROM renders WHERE source_blob = {sha256}) \
               OR EXISTS (SELECT 1 FROM diffs WHERE overlay_blob = {sha256}) \
               OR EXISTS (SELECT 1 FROM variants WHERE image = {sha256}) \
               OR EXISTS (SELECT 1 FROM ignored_changes ic JOIN diffs d ON d.id = ic.diff_id \
                 WHERE d.head_image = {sha256}) \
               OR EXISTS (SELECT 1 FROM gallery_thumbnails WHERE thumb_sha256 = {sha256}) \
               OR EXISTS (SELECT 1 FROM gallery_version_items WHERE sha256 = {sha256} OR thumb_sha256 = {sha256}) \
               OR EXISTS (SELECT 1 FROM renders r, jsonb_array_elements(r.pages) pg \
                 WHERE r.used_at >= now() - interval '24 hours' AND pg->>'image' = {sha256})"
        )
        .scalar()
        .await?;
        if named.is_some() {
            return Ok(Deleted::KeptForNow);
        }
        if let Some(store) = store
            && let Err(e) = store.delete(sha256).await
        {
            tracing::warn!(sha256, error = %e, "retention: store delete failed");
            return Ok(Deleted::StoreFailed);
        }
        db::query!("DELETE FROM blobs WHERE sha256 = {sha256} AND deleting").delete().await?;
        Ok(Deleted::Yes)
    })
    .await
}

/// Every group a build reads from another build that has no rows there: `(build id, group key)`. Each should be none;
/// one means a build shows with snapshots missing (docs/design-storage.md, "no group resolves to zero rows").
///
/// # Errors
/// On a database error.
pub async fn empty_groups() -> laravel::Result<Vec<(i64, String)>> {
    let rows = db::query!(
        "SELECT g.build_id, g.key FROM build_groups g \
         WHERE g.source_build_id IS NOT NULL AND NOT EXISTS ( \
           SELECT 1 FROM snapshots s WHERE s.build_id = g.source_build_id AND s.group_key = g.key) \
         ORDER BY g.build_id, g.key"
    )
    .select()
    .await?;
    Ok(rows
        .iter()
        .filter_map(|r| Some((r.try_get::<i64>("build_id").ok()?, r.try_get::<String>("key").ok()?)))
        .collect())
}

/// Every blob a snapshot needs that isn't in the store: its source file, its pages' head and base images, and their
/// diff overlays. Each should be none. Retention clears a reference before it deletes the object, so one missing means
/// a blob was deleted while still in use (sc-9380) or never arrived. A source whose blob row says it was never uploaded
/// isn't counted when nothing needed it: a document whose render was drawn from another file with the same fingerprint
/// (the client is never asked for its own), a snapshot that failed in the client, a build still receiving, and a build
/// that failed before it finalized. A blob row that's gone (retention deletes it with the object) is never an excuse.
/// Reads the store once per distinct blob, a few at a time.
///
/// # Errors
/// On a database error, or when the store can't be reached.
pub async fn missing_blobs(store: &BlobStore) -> laravel::Result<Vec<String>> {
    use futures_util::{StreamExt, TryStreamExt};
    let rows = db::query!(
        "SELECT s.source_blob AS sha256 FROM snapshots s JOIN builds b ON b.id = s.build_id \
           LEFT JOIN blobs bl ON bl.sha256 = s.source_blob LEFT JOIN renders r ON r.id = s.render_id \
           WHERE s.source_blob IS NOT NULL AND NOT (bl.sha256 IS NOT NULL AND bl.uploaded_at IS NULL AND ( \
             s.error IS NOT NULL OR b.state = 'receiving' OR (b.state = 'failed' AND b.finalized_at IS NULL) \
             OR (r.id IS NOT NULL AND r.source_blob IS DISTINCT FROM s.source_blob))) \
         UNION SELECT head_image FROM snapshot_pages WHERE head_image IS NOT NULL \
         UNION SELECT base_image FROM snapshot_pages WHERE base_image IS NOT NULL \
         UNION SELECT d.overlay_blob FROM snapshot_pages p JOIN diffs d ON d.id = p.diff_id \
           WHERE d.overlay_blob IS NOT NULL \
         ORDER BY 1"
    )
    .select()
    .await?;
    let shas: Vec<String> = rows.iter().map(|r| r.try_get::<String>("sha256")).collect::<Result<_, _>>()?;
    let checked: Vec<(String, bool)> = futures_util::stream::iter(shas)
        .map(|sha| async move { store.exists(&sha).await.map(|found| (sha, found)) })
        .buffered(16)
        .try_collect()
        .await?;
    Ok(checked.into_iter().filter(|(_, found)| !found).map(|(sha, _)| sha).collect())
}
