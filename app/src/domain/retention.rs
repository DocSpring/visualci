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
//! - every current baseline: the newest baseline row per snapshot name on the default branch, and on each branch with
//!   a build in the window,
//! - the snapshots those builds compared against (`base_snapshot_id`),
//! - renders those snapshots use, and any render made in the window or not finished,
//! - variants' images, and any blob created in the window (an upload a build hasn't claimed yet),
//! - page texts any page row or remaining render names, and any text from the last 24 hours (a comparison in flight).
//!
//! A build that registers snapshots while a prune runs isn't in its keep sets, so the prune leaves alone what any
//! snapshot touched in the last day names, and an object whose blob row came back after the delete (a build uploading
//! it again).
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
         UNION SELECT s.source_blob FROM snapshots s JOIN keep_snapshots k ON k.id = s.id \
           WHERE s.source_blob IS NOT NULL \
         UNION SELECT p.head_image FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id \
           WHERE p.head_image IS NOT NULL \
         UNION SELECT p.base_image FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id \
           WHERE p.base_image IS NOT NULL \
         UNION SELECT d.overlay_blob FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id \
           JOIN diffs d ON d.id = p.diff_id WHERE d.overlay_blob IS NOT NULL \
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
         ON CONFLICT DO NOTHING"
    )
    .statement()
    .await?;
    Ok(())
}

/// Delete what nothing needs: rows in one transaction, then the objects in the store. With `dry_run`, only count.
///
/// # Errors
/// On a database error. A failed store delete is counted in the report, not returned: the object is an orphan the
/// next run can't see, which costs storage but breaks nothing.
pub async fn prune(store: Option<&BlobStore>, days: i32, dry_run: bool) -> laravel::Result<Report> {
    let grace = TEXT_GRACE_HOURS;
    let (report, deleted) = db::transaction(async |_| {
        keep_sets(days).await?;
        keep_texts().await?;
        let mut report = Report::default();
        if dry_run {
            let row = db::query!(
                "SELECT \
                   (SELECT count(*) FROM renders WHERE NOT EXISTS \
                     (SELECT 1 FROM keep_renders k WHERE k.id = renders.id))::BIGINT AS renders, \
                   (SELECT count(*) FROM blobs WHERE NOT EXISTS \
                     (SELECT 1 FROM keep_blobs k WHERE k.sha256 = blobs.sha256))::BIGINT AS blobs, \
                   (SELECT COALESCE(sum(size), 0) FROM blobs WHERE NOT EXISTS \
                     (SELECT 1 FROM keep_blobs k WHERE k.sha256 = blobs.sha256))::BIGINT AS bytes, \
                   (SELECT count(*) FROM texts WHERE created_at < now() - make_interval(hours => {grace}) \
                     AND NOT EXISTS (SELECT 1 FROM keep_texts k WHERE k.sha256 = texts.sha256))::BIGINT AS texts"
            )
            .select()
            .await?;
            let row = row.first().ok_or_else(|| laravel::Error::msg("no counts"))?;
            let count =
                |c: &str| -> laravel::Result<i64> { row.try_get(c).map_err(|e| laravel::Error::msg(e.to_string())) };
            report.renders = u64::try_from(count("renders")?).unwrap_or_default();
            report.blobs = u64::try_from(count("blobs")?).unwrap_or_default();
            report.bytes = count("bytes")?;
            report.texts = u64::try_from(count("texts")?).unwrap_or_default();
            // Nothing written: the temporary tables go with the transaction.
            return Ok((report, Vec::new()));
        }
        db::query!(
            "UPDATE snapshots SET render_id = NULL \
             WHERE render_id IS NOT NULL AND updated_at < now() - make_interval(hours => {grace}) \
               AND NOT EXISTS (SELECT 1 FROM keep_renders k WHERE k.id = snapshots.render_id)"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE snapshots SET source_blob = NULL \
             WHERE source_blob IS NOT NULL AND updated_at < now() - make_interval(hours => {grace}) \
               AND NOT EXISTS (SELECT 1 FROM keep_blobs k WHERE k.sha256 = snapshots.source_blob)"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE diffs SET overlay_blob = NULL \
             WHERE overlay_blob IS NOT NULL \
               AND NOT EXISTS (SELECT 1 FROM keep_blobs k WHERE k.sha256 = diffs.overlay_blob)"
        )
        .update()
        .await?;
        report.renders = db::query!(
            "DELETE FROM renders WHERE NOT EXISTS (SELECT 1 FROM keep_renders k WHERE k.id = renders.id) \
                 AND NOT EXISTS (SELECT 1 FROM snapshots s WHERE s.render_id = renders.id \
                   AND s.updated_at >= now() - make_interval(hours => {grace}))"
        )
        .delete()
        .await?;
        report.texts = db::query!(
            "DELETE FROM texts WHERE created_at < now() - make_interval(hours => {grace}) \
               AND NOT EXISTS (SELECT 1 FROM keep_texts k WHERE k.sha256 = texts.sha256)"
        )
        .delete()
        .await?;
        let deleted = db::query!(
            "DELETE FROM blobs WHERE NOT EXISTS (SELECT 1 FROM keep_blobs k WHERE k.sha256 = blobs.sha256) \
               AND NOT EXISTS (SELECT 1 FROM snapshots s WHERE s.source_blob = blobs.sha256 \
                 AND s.updated_at >= now() - make_interval(hours => {grace})) \
             RETURNING sha256, size"
        )
        .select()
        .await?;
        let deleted: Vec<(String, i64)> = deleted
            .iter()
            .filter_map(|r| Some((r.try_get::<String>("sha256").ok()?, r.try_get::<i64>("size").ok()?)))
            .collect();
        Ok((report, deleted))
    })
    .await?;
    let mut report = report;
    for (sha256, size) in deleted {
        report.blobs += 1;
        report.bytes += size;
        // Registered again since the rows went (a build reusing the file, which uploads it anew): the object stays.
        let sha = sha256.as_str();
        let again: Option<String> = db::query!("SELECT sha256 FROM blobs WHERE sha256 = {sha}").scalar().await?;
        if again.is_some() {
            continue;
        }
        if let Some(store) = store
            && let Err(e) = store.delete(&sha256).await
        {
            tracing::warn!(sha256, error = %e, "retention: store delete failed");
            report.store_errors += 1;
        }
    }
    Ok(report)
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
