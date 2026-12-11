//! A branch's screenshot that drifted past the threshold in steps each under it. A build with nothing to review is
//! approved on its own, so it anchors the branch's next build: 20 levels darker in one build and 20 more in the next
//! each passed against the version before, while the pull request's change from what anyone reviewed, 40 levels, was
//! over the threshold, and only its merge queue build asked for a review (#797's review, 11 Dec 2026).
//!
//! So a screenshot that compares unchanged with a base this branch itself passed as unchanged is also compared with
//! the version that base drifted from: back through the branch's own unchanged versions to the first that isn't one, a
//! change someone reviewed or another branch's version (the base branch's). When that comparison finds a change, it
//! stands, and waits for review. Else the first comparison is made again, as it was. A reviewed change plus noise
//! under the threshold still passes: it's measured from the review.
//!
//! A document's older version counts only when it was drawn with the same renderer key (engine, DPI and renderer
//! version) as the snapshot: one drawn another way would differ by its drawing, and is drawn again only as a base
//! (`processing::redraw_base`). Screenshots and images always count.

use laravel::db;
use laravel::model::update;

use super::build_settings::BuildSettings;
use crate::models::{Render, Snapshot};
use crate::storage::BlobStore;

/// How far back through a branch's unchanged versions: a longer run of builds with nothing to review is measured from
/// its last one this far back.
const MAX_DEPTH: i32 = 50;

/// The version `base` drifted from, with its baseline row: back through `branch`'s own unchanged versions. `None`
/// when `base` is that version (a reviewed change, or another branch's).
async fn reviewed(base: &Snapshot, branch: &str) -> laravel::Result<Option<(Snapshot, Option<i64>)>> {
    let (base_id, max_depth) = (base.id, MAX_DEPTH);
    let found: Option<i64> = db::query!(
        "WITH RECURSIVE walk AS ( \
           SELECT s.id, s.state, s.base_snapshot_id, b.branch, 0 AS depth \
           FROM snapshots s JOIN builds b ON b.id = s.build_id WHERE s.id = {base_id} \
           UNION ALL \
           SELECT p.id, p.state, p.base_snapshot_id, pb.branch, w.depth + 1 \
           FROM walk w JOIN snapshots p ON p.id = w.base_snapshot_id JOIN builds pb ON pb.id = p.build_id \
           WHERE w.state = 'unchanged' AND w.branch = {branch} AND w.depth < {max_depth}) \
         SELECT id FROM walk WHERE depth > 0 ORDER BY depth DESC LIMIT 1"
    )
    .scalar()
    .await?;
    let Some(id) = found else { return Ok(None) };
    let Some(snapshot) = Snapshot::find(id).await? else { return Ok(None) };
    let row: Option<i64> =
        db::query!("SELECT id FROM baselines WHERE snapshot_id = {id} ORDER BY id DESC LIMIT 1").scalar().await?;
    Ok(Some((snapshot, row)))
}

/// The renderer key a document snapshot was drawn with.
async fn renderer(snapshot: &Snapshot) -> laravel::Result<Option<String>> {
    Ok(match snapshot.render_id {
        Some(id) => Render::find(id).await?.map(|r| r.renderer),
        None => None,
    })
}

/// Whether `older` can measure `snapshot`: the same kind, and for a document, drawn with the same renderer key.
async fn comparable(snapshot: &Snapshot, older: &Snapshot) -> laravel::Result<bool> {
    if older.kind != snapshot.kind {
        return Ok(false);
    }
    if snapshot.kind != "document" {
        return Ok(true);
    }
    let theirs = renderer(older).await?;
    Ok(theirs.is_some() && theirs == renderer(snapshot).await?)
}

/// [`super::compare::compare`] the snapshot with its base (`own`, with its baseline row), then, when it compares
/// unchanged with a base its branch passed as unchanged, with the version that base drifted from ([`reviewed`]).
/// Returns the baseline row of the version it was compared with in the end.
///
/// # Errors
/// When a comparison fails.
pub(super) async fn compare(
    snapshot: &mut Snapshot,
    store: &BlobStore,
    settings: &BuildSettings<'_>,
    own: (Option<&Snapshot>, Option<i64>),
    branch: &str,
) -> laravel::Result<Option<i64>> {
    let (base, row) = own;
    Box::pin(super::compare::compare(snapshot, store, settings, base)).await?;
    // Text has no threshold: what's unchanged from an unchanged version is unchanged from the one before
    let measured = matches!(snapshot.kind.as_str(), "image" | "document");
    let Some(base) = base.filter(|b| measured && b.kind == snapshot.kind && snapshot.state == "unchanged") else {
        return Ok(row);
    };
    let Some((from, from_row)) = reviewed(base, branch).await? else { return Ok(row) };
    if from.source_fingerprint == snapshot.source_fingerprint || !comparable(snapshot, &from).await? {
        return Ok(row);
    }
    Box::pin(super::compare::compare(snapshot, store, settings, Some(&from))).await?;
    if snapshot.state == "changed" {
        return Ok(from_row);
    }
    Box::pin(super::compare::compare(snapshot, store, settings, Some(base))).await?;
    Ok(row)
}

/// Record which approval row a snapshot was compared with (for "approved locally by …").
///
/// # Errors
/// On a database error.
pub(super) async fn set_baseline_id(snapshot: &mut Snapshot, row: Option<i64>) -> laravel::Result<()> {
    if snapshot.baseline_id != row {
        update!(snapshot { baseline_id: row }).await?;
    }
    Ok(())
}
