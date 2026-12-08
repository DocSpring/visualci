//! Merged pull requests' approvals: which of a pull request's builds count for its merge, whose approvals lapsed, and
//! which merged approvals still stand for a build ([`standing`]).

use std::collections::HashMap;

use laravel::db;

use crate::models::{Baseline, Snapshot};

type Key = (String, String, String);

fn key(r: &Baseline) -> Key {
    (r.name.clone(), r.platform.clone(), r.environment.clone())
}

/// A version's content, when it's known: its fingerprint (none for a removal, or a row from before fingerprints).
fn content(id: Option<i64>, from: &HashMap<i64, Snapshot>) -> Option<String> {
    id.and_then(|id| from.get(&id)).map(|s| s.source_fingerprint.clone()).filter(|f| !f.is_empty())
}

/// The rows of [`super::resolve_inner`] without the merged approvals that no longer stand. A merged pull request's
/// approval stands only when it was made over the version the build would compare with without it (a newer approval's,
/// else the anchor's), or approves that same content. Over another version (the base branch changed the snapshot after
/// the pull request branched, through another merge or approval) nobody compared the two: the base branch's version
/// stands, and a build that differs from it waits for review. Otherwise a pull request branched before another merge
/// takes the base branch back to the version it branched from (VisualCI main build #3247: #504's approval of the
/// first-run token page, made before #502 added a row to it, was copied at #504's merge and put main back to the page
/// without the row). With several merges, the farthest in the build's history comes first, and each that stands is the
/// version the next one must have been made over. A pull request that changed a snapshot twice made its later
/// approval over its own earlier one: that chain counts back to the version it started from. Where a version's content isn't known (a removal, no fingerprint),
/// the approval stands.
///
/// # Errors
/// On a database error.
pub(super) async fn standing(
    rows: Vec<Baseline>,
    anchor: &HashMap<(String, String), Snapshot>,
    rank: impl Fn(&Baseline) -> (bool, i64),
    nearness: impl Fn(&Baseline) -> usize,
) -> laravel::Result<Vec<Baseline>> {
    let (mut merged, mut out): (Vec<Baseline>, Vec<Baseline>) = rows.into_iter().partition(|r| r.approval == "merged");
    if merged.is_empty() {
        return Ok(out);
    }
    // The version each snapshot has without the merges: the best other row's, else the anchor's.
    let mut other: HashMap<Key, &Baseline> = HashMap::new();
    for r in &out {
        if other.get(&key(r)).is_none_or(|o| rank(o) < rank(r)) {
            other.insert(key(r), r);
        }
    }
    let ids: Vec<i64> = merged.iter().chain(other.values().copied()).filter_map(|r| r.snapshot_id).collect();
    let approved = super::load(&ids).await?;
    let base_ids: Vec<i64> = merged.iter().filter_map(|r| approved.get(&r.snapshot_id?)?.base_snapshot_id).collect();
    let bases = super::load(&base_ids).await?;
    let mut version: HashMap<Key, Option<String>> =
        other.into_iter().map(|(k, r)| (k, content(r.snapshot_id, &approved))).collect();

    merged.sort_by_key(|r| std::cmp::Reverse(nearness(r)));
    for r in merged {
        let k = key(&r);
        let now = version.get(&k).cloned().unwrap_or_else(|| {
            anchor
                .get(&(k.0.clone(), k.1.clone()))
                .filter(|s| s.environment == k.2)
                .and_then(|s| Some(s.source_fingerprint.clone()).filter(|f| !f.is_empty()))
        });
        let theirs = r.snapshot_id.and_then(|id| approved.get(&id));
        let stands = match (&now, theirs) {
            (Some(now), Some(theirs)) => {
                let own = content(Some(theirs.id), &approved);
                // The version the pull request's reviewer compared it with: none when the pull request added it.
                let over = theirs.base_snapshot_id.map(|id| content(Some(id), &bases));
                own.is_none() || own.as_ref() == Some(now) || over.is_some_and(|o| o.is_none_or(|o| &o == now))
            }
            _ => true,
        };
        // Made over the pull request's own earlier approval (a second change to the same snapshot): it stands when
        // that chain of approvals on its branch goes back to this version.
        let stands = stands
            || match (&now, theirs.and_then(|t| t.base_snapshot_id).map(|id| content(Some(id), &bases))) {
                (Some(now), Some(Some(over))) => own_chain_reaches(&r, over, now).await?,
                _ => false,
            };
        if stands {
            version.insert(k, theirs.and_then(|t| content(Some(t.id), &approved)));
            out.push(r);
        }
    }
    out.sort_by_key(|r| r.id);
    Ok(out)
}

/// Whether a merged approval made over `over` goes back to `now` through its pull request's own approvals of that
/// snapshot: each one's version approved over the one before, on the pull request's branch, up to its build.
async fn own_chain_reaches(merged: &Baseline, mut over: String, now: &str) -> laravel::Result<bool> {
    let Some(build) = crate::models::Build::find(merged.build_id).await? else { return Ok(false) };
    let (project_id, build_name, upto) = (merged.project_id, merged.build_name.as_str(), merged.build_id);
    let (name, platform, environment) = (merged.name.as_str(), merged.platform.as_str(), merged.environment.as_str());
    let branch = build.branch.as_str();
    let mut seen = std::collections::HashSet::new();
    while seen.insert(over.clone()) && seen.len() <= 50 {
        let before: Option<String> = db::query!(
            "SELECT b.source_fingerprint FROM baselines bl JOIN snapshots s ON s.id = bl.snapshot_id \
             JOIN snapshots b ON b.id = s.base_snapshot_id \
             WHERE bl.project_id = {project_id} AND bl.build_name = {build_name} AND bl.name = {name} \
               AND bl.platform = {platform} AND bl.environment = {environment} AND bl.branch = {branch} \
               AND bl.approval IN ('review', 'carried') AND bl.build_id <= {upto} AND s.source_fingerprint = {over} \
             ORDER BY bl.id DESC LIMIT 1"
        )
        .scalar()
        .await?;
        match before.filter(|f| !f.is_empty()) {
            Some(f) if f == now => return Ok(true),
            Some(f) => over = f,
            None => return Ok(false),
        }
    }
    Ok(false)
}

/// The newest of a merged pull request's builds whose approvals count for its merge: its build at its head commit
/// (else the newest made before the merge was first recorded). Approvals of later builds (the branch name reused) don't.
pub(super) async fn merge_upto(project_id: i64, head_branch: &str, merge_commit: &str) -> laravel::Result<i64> {
    Ok(db::query!(
        "SELECT COALESCE( \
           (SELECT MAX(b.id) FROM builds b JOIN merges m ON m.project_id = b.project_id \
              AND m.head_branch = b.branch AND m.merge_commit = {merge_commit} AND b.commit_sha = m.head_sha \
            WHERE b.project_id = {project_id} AND b.branch = {head_branch}), \
           (SELECT MAX(b.id) FROM builds b JOIN merges m ON m.project_id = b.project_id \
              AND m.head_branch = b.branch AND m.merge_commit = {merge_commit} \
            WHERE b.project_id = {project_id} AND b.branch = {head_branch} AND b.created_at <= m.created_at), 0)"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

/// The approvals on a branch (approver and review, as a JSON array of pairs) whose approver may no longer approve.
pub(super) async fn lapsed_approvals(project_id: i64, branch: &str) -> laravel::Result<serde_json::Value> {
    let project = crate::models::Project::find_or_fail(project_id).await?;
    let pairs = db::query!(
        "SELECT DISTINCT approved_by, review_id FROM baselines \
         WHERE project_id = {project_id} AND branch = {branch} AND mode = 'ci'"
    )
    .select()
    .await?;
    let mut lapsed = Vec::new();
    for r in pairs {
        let (by, review): (Option<i64>, Option<i64>) = (r.try_get("approved_by")?, r.try_get("review_id")?);
        if !crate::domain::approvers::still_approves(&project, by, review).await? {
            lapsed.push(serde_json::json!([by, review]));
        }
    }
    Ok(serde_json::Value::Array(lapsed))
}
