//! Retention: deleting the images (and PDFs and render rows) that nothing needs any more. Build, snapshot, page and
//! diff rows stay, so history, counts and diff regions remain; their images show as expired.
//!
//! Kept:
//! - everything a build from the retention window (90 days) uses, plus its base build's,
//! - builds still receiving or processing,
//! - the newest completed CI build of each project and build name on the default branch,
//! - every current baseline: the newest baseline row per snapshot name on the default branch, and on each branch with
//!   a build in the window,
//! - the snapshots those builds compared against (`base_snapshot_id`),
//! - renders those snapshots use, and any render made in the window or not finished,
//! - variants' images, and any blob created in the window (an upload a build hasn't claimed yet).
//!
//! Ignored-change fingerprints are rows, not blobs, and are never deleted.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement, TransactionTrait};

use crate::blobstore::BlobStore;

/// How long a build's images are kept once nothing else needs them.
pub const RETENTION_DAYS: i64 = 90;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub renders: u64,
    pub blobs: u64,
    pub bytes: i64,
    /// Blob objects the store didn't delete (they stay as orphans; the rows are gone).
    pub store_errors: u64,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} renders, {} blobs ({:.1} MB){}",
            self.renders,
            self.blobs,
            self.bytes as f64 / 1_000_000.0,
            if self.store_errors > 0 { format!(", {} store deletes failed", self.store_errors) } else { String::new() }
        )
    }
}

/// The keep sets, as temporary tables dropped at the end of the transaction.
const KEEP: &str = r"
CREATE TEMP TABLE keep_builds (id BIGINT PRIMARY KEY) ON COMMIT DROP;
INSERT INTO keep_builds
SELECT id FROM builds
WHERE COALESCE(completed_at, created_at) > now() - make_interval(days => $1) OR state IN ('receiving', 'processing')
UNION
SELECT id FROM (
  SELECT DISTINCT ON (b.project_id, b.name) b.id FROM builds b JOIN projects p ON p.id = b.project_id
  WHERE b.branch = p.default_branch AND b.mode = 'ci' AND b.state = 'completed'
  ORDER BY b.project_id, b.name, b.id DESC
) newest
ON CONFLICT DO NOTHING;
INSERT INTO keep_builds
SELECT b.base_build_id FROM builds b JOIN keep_builds k ON k.id = b.id WHERE b.base_build_id IS NOT NULL
ON CONFLICT DO NOTHING;

CREATE TEMP TABLE keep_snapshots (id BIGINT PRIMARY KEY) ON COMMIT DROP;
INSERT INTO keep_snapshots SELECT s.id FROM snapshots s JOIN keep_builds k ON k.id = s.build_id;
INSERT INTO keep_snapshots
SELECT snapshot_id FROM (
  SELECT DISTINCT ON (bl.project_id, bl.build_name, bl.name, bl.platform, bl.environment, bl.branch) bl.snapshot_id
  FROM baselines bl JOIN projects p ON p.id = bl.project_id
  WHERE bl.branch = p.default_branch OR EXISTS (
    SELECT 1 FROM builds b WHERE b.project_id = bl.project_id AND b.branch = bl.branch
      AND b.created_at > now() - make_interval(days => $1))
  ORDER BY bl.project_id, bl.build_name, bl.name, bl.platform, bl.environment, bl.branch, bl.id DESC
) current WHERE snapshot_id IS NOT NULL
ON CONFLICT DO NOTHING;
INSERT INTO keep_snapshots
SELECT s.base_snapshot_id FROM snapshots s JOIN keep_snapshots k ON k.id = s.id WHERE s.base_snapshot_id IS NOT NULL
ON CONFLICT DO NOTHING;

CREATE TEMP TABLE keep_renders (id BIGINT PRIMARY KEY) ON COMMIT DROP;
INSERT INTO keep_renders
SELECT s.render_id FROM snapshots s JOIN keep_snapshots k ON k.id = s.id WHERE s.render_id IS NOT NULL
UNION
SELECT id FROM renders WHERE created_at > now() - make_interval(days => $1) OR state <> 'done'
ON CONFLICT DO NOTHING;

CREATE TEMP TABLE keep_blobs (sha256 TEXT PRIMARY KEY) ON COMMIT DROP;
INSERT INTO keep_blobs
SELECT sha256 FROM blobs WHERE created_at > now() - make_interval(days => $1)
UNION SELECT image FROM variants
UNION SELECT s.source_blob FROM snapshots s JOIN keep_snapshots k ON k.id = s.id WHERE s.source_blob IS NOT NULL
UNION SELECT p.head_image FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id
  WHERE p.head_image IS NOT NULL
UNION SELECT p.base_image FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id
  WHERE p.base_image IS NOT NULL
UNION SELECT d.overlay_blob FROM snapshot_pages p JOIN keep_snapshots k ON k.id = p.snapshot_id
  JOIN diffs d ON d.id = p.diff_id WHERE d.overlay_blob IS NOT NULL
UNION SELECT r.source_blob FROM renders r JOIN keep_renders k ON k.id = r.id
UNION SELECT pg->>'image' FROM renders r JOIN keep_renders k ON k.id = r.id, jsonb_array_elements(r.pages) pg
ON CONFLICT DO NOTHING;
";

/// What goes, once the keep sets exist.
const DELETE: &str = r"
UPDATE snapshots SET render_id = NULL
WHERE render_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM keep_renders k WHERE k.id = snapshots.render_id);
UPDATE snapshots SET source_blob = NULL
WHERE source_blob IS NOT NULL AND NOT EXISTS (SELECT 1 FROM keep_blobs k WHERE k.sha256 = snapshots.source_blob);
UPDATE diffs SET overlay_blob = NULL
WHERE overlay_blob IS NOT NULL AND NOT EXISTS (SELECT 1 FROM keep_blobs k WHERE k.sha256 = diffs.overlay_blob);
";

/// Delete what nothing needs: rows in one transaction, then the objects in the store. With `dry_run`, only count.
///
/// # Errors
/// On a database error. A failed store delete is counted in the report, not returned: the object is an orphan the
/// next run can't see, which costs storage but breaks nothing.
pub async fn prune(db: &DatabaseConnection, store: Option<&BlobStore>, days: i64, dry_run: bool) -> Result<Report> {
    let txn = db.begin().await?;
    let days = i32::try_from(days).map_err(|_| Error::string("days is too large"))?;
    // Statements with parameters run one at a time.
    for statement in KEEP.split(";\n").map(str::trim).filter(|s| !s.is_empty()) {
        let values: Vec<sea_orm::Value> = if statement.contains("$1") { vec![days.into()] } else { vec![] };
        txn.execute_raw(Statement::from_sql_and_values(DbBackend::Postgres, statement, values)).await?;
    }
    let count = |sql: &str| Statement::from_string(DbBackend::Postgres, sql.to_string());
    let gone_renders = "FROM renders WHERE NOT EXISTS (SELECT 1 FROM keep_renders k WHERE k.id = renders.id)";
    let gone_blobs = "FROM blobs WHERE NOT EXISTS (SELECT 1 FROM keep_blobs k WHERE k.sha256 = blobs.sha256)";
    let mut report = Report::default();
    if dry_run {
        let row = txn
            .query_one_raw(count(&format!(
                "SELECT (SELECT count(*) {gone_renders}) AS renders, (SELECT count(*) {gone_blobs}) AS blobs, \
                 (SELECT COALESCE(sum(size), 0)::BIGINT {gone_blobs}) AS bytes"
            )))
            .await?
            .ok_or_else(|| Error::string("no counts"))?;
        report.renders = row.try_get::<i64>("", "renders")? as u64;
        report.blobs = row.try_get::<i64>("", "blobs")? as u64;
        report.bytes = row.try_get("", "bytes")?;
        txn.rollback().await?;
        return Ok(report);
    }
    txn.execute_unprepared(DELETE).await?;
    report.renders = txn.execute_raw(count(&format!("DELETE {gone_renders}"))).await?.rows_affected();
    let deleted = txn.query_all_raw(count(&format!("DELETE {gone_blobs} RETURNING sha256, size"))).await?;
    txn.commit().await?;

    for row in deleted {
        let sha256: String = row.try_get("", "sha256")?;
        report.blobs += 1;
        report.bytes += row.try_get::<i64>("", "size")?;
        if let Some(store) = store
            && let Err(e) = store.delete(&sha256).await
        {
            tracing::warn!(sha256, error = %e, "retention: store delete failed");
            report.store_errors += 1;
        }
    }
    Ok(report)
}
