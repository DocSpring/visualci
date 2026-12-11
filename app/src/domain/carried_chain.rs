//! Approvals carried along a chain of steps (`carried_approvals`). A pull request often approves its change in steps:
//! main's red turned blue in one build, the blue turned purple in the next (a fix after review). Its merge queue build,
//! or its own build after a rebase, shows purple over main's red, a diff no single review saw. But every pixel that
//! differs between red and purple differs in one of the steps, so the steps together cover the whole change: the
//! approval carries when approved steps on the build's branches lead from the build's base version to its version.
//! #796's queue build #5527 asked again for what builds #5523 and #5525 had approved in two steps (11 Dec 2026).
//!
//! Each step must still stand: approved by a review (a `review` baseline row, which only `reviews::review` writes: an
//! automatic approval, carried, inherited or merged, is never a step), its row still there (so it wasn't withdrawn), and
//! its version not rejected on the branch since. Every step's approver must still approve (`approvers::still_approves`):
//! someone on the can't-approve list approving the first step and an approver the second isn't an approver's review of
//! the change. The last step must still be its branch's newest approved version of the snapshot, and its approval is
//! the one carried.
//!
//! A chain is one pull request's: every step on one branch, the build's own or, for a merge queue build, the head
//! branch of the pull request it queues. Never other entries of its queue group: splicing two pull requests' steps
//! isn't what anyone approved.
//!
//! A step under the threshold or tolerance never joins a chain: it isn't an approved changed snapshot, and records no
//! baseline, so the pull request's next build still compares with the base branch's version and shows the whole
//! change.

use laravel::db;

use crate::models::{Build, Project};

/// How many steps a chain may have: a pull request reworking a snapshot more often than this waits for review.
const MAX_STEPS: i32 = 8;

/// The build's changed snapshots whose change approved steps cover, each with the last step's approval.
///
/// # Errors
/// On a database error.
pub(super) async fn found(build: &Build, project: &Project) -> laravel::Result<Vec<super::carried_approvals::Found>> {
    let mut branches = vec![build.branch.clone()];
    if let Some(pr) = super::merge_queue::queued_pr(&build.branch) {
        branches.extend(super::merge_queue::head_branch(build.project_id, pr).await?);
    }
    let (id, max_steps) = (build.id, MAX_STEPS);
    let rows = db::query!(
        "WITH RECURSIVE steps AS ( \
           SELECT s2.name, s2.platform, s2.environment, base2.source_fingerprint AS from_fp, \
             s2.source_fingerprint AS to_fp, b2.branch, bl.id AS bl_id, bl.approved_by, bl.review_id \
           FROM builds b JOIN builds b2 ON b2.project_id = b.project_id AND b2.name = b.name \
             AND b2.environment = b.environment AND b2.mode = 'ci' AND b2.id < b.id AND b2.branch IN ({...branches}) \
           JOIN snapshots s2 ON s2.build_id = b2.id AND s2.state = 'changed' AND s2.review = 'approved' \
             AND s2.source_fingerprint <> '' \
           JOIN snapshots base2 ON base2.id = s2.base_snapshot_id AND base2.source_fingerprint <> '' \
           JOIN baselines bl ON bl.build_id = b2.id AND bl.snapshot_id = s2.id AND bl.approval = 'review' \
           WHERE b.id = {id} AND NOT EXISTS ( \
             SELECT 1 FROM snapshots s3 JOIN builds b3 ON b3.id = s3.build_id \
               JOIN reviews r3 ON r3.build_id = b3.id AND r3.action = 'reject' \
                 AND r3.snapshot_ids @> jsonb_build_array(s3.id) \
             WHERE b3.project_id = b.project_id AND b3.name = b.name AND b3.branch IN ({...branches}) \
               AND b3.environment = b.environment AND b3.mode = 'ci' AND b3.id <> b.id \
               AND s3.name = s2.name AND s3.platform = s2.platform AND s3.source_fingerprint = s2.source_fingerprint \
               AND s3.review = 'rejected' AND r3.created_at > bl.created_at)), \
         chain AS ( \
           SELECT s.id AS snapshot_id, s.source_fingerprint AS target, st.to_fp AS reached, 1 AS depth, \
             st.branch, st.bl_id, st.approved_by, st.review_id, \
             jsonb_build_array(jsonb_build_array(st.approved_by, st.review_id)) AS approvals \
           FROM snapshots s JOIN snapshots base ON base.id = s.base_snapshot_id \
           JOIN steps st ON (st.name, st.platform, st.environment) = (s.name, s.platform, s.environment) \
             AND st.from_fp = base.source_fingerprint \
           WHERE s.build_id = {id} AND s.state = 'changed' AND s.review IS NULL AND NOT s.sourced \
             AND s.platform <> 'visualci' AND s.source_fingerprint <> '' AND base.source_fingerprint <> '' \
           UNION ALL \
           SELECT c.snapshot_id, c.target, st.to_fp, c.depth + 1, st.branch, st.bl_id, st.approved_by, st.review_id, \
             c.approvals || jsonb_build_array(jsonb_build_array(st.approved_by, st.review_id)) \
           FROM chain c JOIN snapshots s ON s.id = c.snapshot_id \
           JOIN steps st ON (st.name, st.platform, st.environment) = (s.name, s.platform, s.environment) \
             AND st.from_fp = c.reached AND st.branch = c.branch \
           WHERE c.reached <> c.target AND c.depth < {max_steps}) \
         SELECT c.snapshot_id, s.name, s.platform, c.approved_by, c.review_id, c.approvals \
         FROM chain c JOIN snapshots s ON s.id = c.snapshot_id JOIN builds b ON b.id = s.build_id \
         WHERE c.reached = c.target AND c.depth > 1 AND NOT EXISTS ( \
           SELECT 1 FROM baselines later LEFT JOIN snapshots ls ON ls.id = later.snapshot_id \
           WHERE later.project_id = b.project_id AND later.build_name = b.name AND later.branch = c.branch \
             AND later.name = s.name AND later.platform = s.platform AND later.environment = s.environment \
             AND later.id > c.bl_id AND later.build_id <> b.id \
             AND (ls.id IS NULL OR ls.source_fingerprint <> c.target)) \
         ORDER BY c.snapshot_id, c.bl_id DESC"
    )
    .select()
    .await?;
    // The first chain per snapshot (its newest last step) whose every step's approver still approves
    let mut out: Vec<super::carried_approvals::Found> = Vec::new();
    for row in &rows {
        let found = super::carried_approvals::found_in(std::slice::from_ref(row))?;
        let Some(f) = found.into_iter().next() else { continue };
        if out.iter().any(|o| o.2 == f.2) {
            continue;
        }
        let steps: Vec<(Option<i64>, Option<i64>)> = serde_json::from_value(row.try_get("approvals")?)
            .map_err(|e| laravel::Error::msg(format!("a chain's approvals: {e}")))?;
        let mut all = true;
        for (approved_by, review_id) in steps {
            all = all && super::approvers::still_approves(project, approved_by, review_id).await?;
        }
        if all {
            out.push(f);
        }
    }
    Ok(out)
}
