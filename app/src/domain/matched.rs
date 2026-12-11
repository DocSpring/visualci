//! A pull request's changes made only of a merged pull request's approved change ([`super::matching`]), approved as
//! that pull request's. A pull request that changed a screen, then took main's later change to the same screen, shows
//! main's change again over its own approved version: no fingerprint on main matches a screen with both changes, so
//! it isn't "already on main". #763's journeys build 5345 asked again for 17 homepage shots whose only change was
//! #768's approved sentence (11 Dec 2026), and every open pull request that changed the homepage would have too. The
//! merge queue build that merges them settles the same picture by composition ([`super::composition`]).
//!
//! Only on a pull request's build: a base branch build's picture becomes every branch's baseline, so there it stays a
//! hint. Only over an approved version: a change over the branch's own unreviewed one would approve that too. And not
//! where the branch changed it itself: over the branch's own changed version, a change in a region of the branch's
//! own change (a revert of main's change, then main's change again) is the branch's to review, as for
//! `on_main` (review of #675).

use laravel::db;

use super::baselines::base_branch;
use crate::models::{Build, Project, Snapshot};

/// Approve the build's changed snapshots that match a merged pull request's approved change, with that approval,
/// recorded as `carried` from the build that made it (`inherited_from_build_id`), so a later rejection of that build
/// withdraws them (`inherited::unsettle_on_rejection`). Runs in the conclusion's transaction, after `on_main::settle`.
/// A snapshot waits for review when what it was compared with isn't an approved version, or its change touches a region
/// the branch's own version changed; when the approval was rejected since or its approver may no longer approve here;
/// or when a comment thread holds it (here or on the matched build's branch). Nothing settles in a build with a failed
/// snapshot. Returns how many it approved.
///
/// # Errors
/// On a database error.
pub async fn settle(build: &Build) -> laravel::Result<usize> {
    if build.mode != "ci" || super::merge_queue::queue_base(&build.branch).is_some() {
        return Ok(0);
    }
    let Some(project) = Project::find(build.project_id).await? else { return Ok(0) };
    if build.branch == base_branch(build, &project) {
        return Ok(0);
    }
    let (id, project_id, suite) = (build.id, build.project_id, build.name.as_str());
    let failed: Option<i32> =
        db::query!("SELECT 1 FROM snapshots WHERE build_id = {id} AND state = 'failed' LIMIT 1").scalar().await?;
    if failed.is_some() {
        return Ok(0);
    }
    // Compared with an approved version (one a baseline holds), and the approval it matched still standing: its
    // baseline row (this project's and suite's, for this snapshot, made by the matched build), with no rejection of
    // that snapshot on its branch or the matched build's since
    let rows = db::query!(
        "SELECT s.id, s.matches_build_id, bl.approved_by, bl.review_id, s.base_snapshot_id, bs.state AS base_state, \
           bb.branch AS base_branch, mb.branch AS matched_branch FROM snapshots s \
         JOIN snapshots bs ON bs.id = s.base_snapshot_id JOIN builds bb ON bb.id = bs.build_id \
         JOIN baselines bl ON bl.id = s.matches_baseline_id AND bl.project_id = {project_id} \
           AND bl.build_name = {suite} AND bl.name = s.name AND bl.platform = s.platform \
           AND bl.approval IN ('merged', 'review', 'carried') \
         LEFT JOIN reviews mr ON mr.id = bl.review_id \
         JOIN builds mb ON mb.id = s.matches_build_id AND mb.project_id = {project_id} \
         WHERE s.build_id = {id} AND COALESCE(mr.build_id, bl.build_id) = s.matches_build_id \
           AND s.state = 'changed' AND s.review IS NULL AND NOT s.sourced \
           AND EXISTS (SELECT 1 FROM baselines own WHERE own.project_id = {project_id} \
             AND own.snapshot_id = s.base_snapshot_id) \
           AND NOT EXISTS (SELECT 1 FROM reviews r JOIN builds b3 ON b3.id = r.build_id \
             JOIN snapshots s3 ON s3.build_id = b3.id AND r.snapshot_ids @> jsonb_build_array(s3.id) \
             WHERE r.action = 'reject' AND b3.project_id = bl.project_id AND b3.branch IN (bl.branch, mb.branch) \
               AND s3.name = s.name AND s3.platform = s.platform AND r.created_at > bl.created_at)"
    )
    .select()
    .await?;
    let mut settled = 0;
    for r in rows {
        let (sid, from): (i64, i64) = (r.try_get("id")?, r.try_get("matches_build_id")?);
        let (approved_by, review_id) =
            (r.try_get::<Option<i64>>("approved_by")?, r.try_get::<Option<i64>>("review_id")?);
        if !super::approvers::still_approves(&project, approved_by, review_id).await? {
            continue;
        }
        let (base, base_state, base_branch): (i64, String, String) =
            (r.try_get("base_snapshot_id")?, r.try_get("base_state")?, r.try_get("base_branch")?);
        if base_branch == build.branch && base_state != "unchanged" && overlaps_own(sid, base, &base_state).await? {
            continue;
        }
        let s = Snapshot::find_or_fail(sid).await?;
        let key = [(s.name.clone(), s.platform.clone())];
        // A thread open here, or on the snapshot on the matched build's branch, as for composition
        let matched_branch: String = r.try_get("matched_branch")?;
        let mut held = false;
        for branch in [&build.branch, &matched_branch] {
            let open = super::comments::open_on(build.project_id, branch, &key).await?;
            held |= open.iter().any(|t| super::comments::holds(t, &build.branch));
        }
        if held {
            continue;
        }
        db::query!("UPDATE snapshots SET review = 'approved', updated_at = now() WHERE id = {sid}").update().await?;
        // `carried`, so the pull request's merge takes the picture to its base branch (an `inherited` row stays
        // behind: main's build after the merge would ask again for the pull request's own change); with the build it
        // came from, so rejecting that build withdraws it
        super::baselines::record(build, &[&s], approved_by, review_id, "carried").await?;
        db::query!(
            "UPDATE baselines SET inherited_from_build_id = {from} \
             WHERE build_id = {id} AND snapshot_id = {sid} AND approval = 'carried' AND inherited_from_build_id IS NULL"
        )
        .update()
        .await?;
        settled += 1;
    }
    Ok(settled)
}

/// Whether the snapshot's change touches a region the branch's own version (`base`, in `base_state`) changed: on the
/// same page, overlapping boxes, or a page of either whose size changed. A version the branch added is its own
/// everywhere.
async fn overlaps_own(snapshot: i64, base: i64, base_state: &str) -> laravel::Result<bool> {
    if base_state != "changed" {
        return Ok(true);
    }
    let (ours, own) = (super::matching::page_changes(snapshot).await?, super::matching::page_changes(base).await?);
    let meets = |a: &visualci_core::diff::Region, b: &visualci_core::diff::Region| {
        a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
    };
    Ok(ours.iter().any(|page| {
        own.iter().filter(|o| o.position == page.position).any(|o| {
            page.size_changed || o.size_changed || page.regions.iter().any(|a| o.regions.iter().any(|b| meets(a, b)))
        })
    }))
}
