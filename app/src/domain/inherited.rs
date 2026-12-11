//! Changes a pull request build only inherited from its base branch. When the base branch's newest build on the PR's
//! history (the default branch's, unless the PR names another base) is still waiting for review, its changes aren't
//! baselines yet, and the PR build compares with the approved build underneath it, so every PR build made after it
//! shows them again: a reviewer can't tell the PR's own changes from main's backlog (2 Dec 2026, PR 3:
//! 98 changes, none of them the PR's). A PR build's change that's exactly the base build's unreviewed change (the same
//! snapshot, the same new content) is marked inherited, and the build says "N changes are already on main and
//! unreviewed (build #X)". Approval and the check still go by approved baselines: this only says where a change came
//! from.

use std::collections::{HashMap, HashSet};

use laravel::db;
use laravel::model::update;

use super::snapshots::{is_change, is_config_item};
use crate::models::{Build, Project, Snapshot};

/// A PR build's inherited changes: the base build they're unreviewed in, and which of this build's snapshots they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inherited {
    pub build: i32,
    pub branch: String,
    pub snapshot_ids: HashSet<i64>,
}

impl Inherited {
    /// "3 changes are already on main and unreviewed (build #77)".
    #[must_use]
    pub fn note(&self) -> String {
        let n = self.snapshot_ids.len();
        let changes = if n == 1 { "change is" } else { "changes are" };
        format!("{n} {changes} already on {} and unreviewed (build #{})", self.branch, self.build)
    }

    /// For an API answer: the base build, how many, and the sentence.
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({ "build": self.build, "branch": self.branch, "count": self.snapshot_ids.len(), "note": self.note() })
    }
}

/// The build's changes that are an unreviewed base-branch build's unreviewed changes: the nearest build of the base
/// branch (`baselines::base_branch`, or the default branch when the named one has no builds) on this build's history
/// that's still waiting for review, when it's nearer than the approved build this one was compared with, and this
/// build isn't on that branch. The pull request's own earlier builds don't count. `None` when there are none.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build, project: &Project) -> laravel::Result<Option<Inherited>> {
    let named = super::baselines::base_branch(build, project);
    let base_branch = if named == project.default_branch || super::baselines::branch_has_builds(build, named).await? {
        named
    } else {
        project.default_branch.as_str()
    };
    if build.branch == base_branch {
        return Ok(None);
    }
    let Some(base) = super::baselines::nearest_pending_on(build, base_branch).await? else { return Ok(None) };
    // Nearer than the anchor in this build's history (or, at the same commit, newer): else the anchor already holds
    // whatever was approved since. An anchor that sent nothing holds only what it copied (`baselines::observed`).
    if let Some(anchor) = match build.base_build_id {
        Some(id) => Build::find(id).await?,
        None => None,
    } {
        let anchor = Box::pin(super::baselines::observed(&anchor)).await?;
        let history = super::baselines::ancestry(build);
        let at = |sha: &str| history.iter().position(|c| c == sha).unwrap_or(usize::MAX);
        let (pending_at, anchor_at) = (at(&base.commit_sha), at(&anchor.commit_sha));
        if pending_at > anchor_at || (pending_at == anchor_at && base.id < anchor.id) {
            return Ok(None);
        }
    }
    // The base build's changes that nobody has approved, by snapshot.
    let pending: HashMap<(String, String), Snapshot> = super::snapshots::of_build(base.id)
        .await?
        .into_iter()
        .filter(|s| is_change(s) && !is_config_item(s) && s.review.as_deref() != Some("approved"))
        .map(|s| ((s.name.clone(), s.platform.clone()), s))
        .collect();
    if pending.is_empty() {
        return Ok(None);
    }
    let snapshot_ids: HashSet<i64> = super::snapshots::of_build(build.id)
        .await?
        .into_iter()
        .filter(|s| is_change(s) && !is_config_item(s))
        .filter(|s| {
            pending.get(&(s.name.clone(), s.platform.clone())).is_some_and(|p| {
                if s.state == "removed" {
                    p.state == "removed"
                } else {
                    p.state != "removed"
                        && !s.source_fingerprint.is_empty()
                        && p.source_fingerprint == s.source_fingerprint
                }
            })
        })
        .map(|s| s.id)
        .collect();
    if snapshot_ids.is_empty() {
        return Ok(None);
    }
    Ok(Some(Inherited { build: base.number, branch: base.branch, snapshot_ids }))
}

/// A base-branch build was approved: the open pull request builds on top of it (its commit is in their history), and
/// the other branches' builds of its very commit (main's build of a merge queue group's commit, made before the queue
/// build's review), whose every remaining change is exactly one of its approved changes (the same snapshot, the same
/// new content) are approved with it, as reviewed there. Without this they stayed pending with nothing of their own to
/// review, and blocked their pull requests' checks until someone approved each by hand (DocSpring/visualci main build
/// #1935 and the PR builds made before its review). The same goes for the build's own branch's newer builds made before
/// the review: compared with the approved build underneath, they showed its change again, marked approved elsewhere, and
/// their checks waited (docspring/fleetlayer main build #2863 after #2848's approval, 9 Dec 2026). A build with a failed snapshot, a change under an open comment
/// thread, or a change whose approver may no longer approve here (`approvers::approval_settles`), waits as usual.
/// Returns their ids, for their checks.
///
/// # Errors
/// On a database error.
pub async fn settle_on_approval(build: &Build) -> laravel::Result<Vec<i64>> {
    if build.mode != "ci" || build.review_state != "approved" {
        return Ok(Vec::new());
    }
    // This build's approved changes, with the review that approved each.
    let approved: HashMap<(String, String), Snapshot> = super::snapshots::of_build(build.id)
        .await?
        .into_iter()
        .filter(|s| is_change(s) && !is_config_item(s) && s.review.as_deref() == Some("approved"))
        .map(|s| ((s.name.clone(), s.platform.clone()), s))
        .collect();
    if approved.is_empty() {
        return Ok(Vec::new());
    }
    let (id, project_id, name, environment, branch, sha) = (
        build.id,
        build.project_id,
        build.name.as_str(),
        build.environment.as_str(),
        build.branch.as_str(),
        build.commit_sha.as_str(),
    );
    let reviews = db::query!(
        "SELECT bl.name, bl.platform, bl.approved_by, bl.review_id FROM baselines bl \
         WHERE bl.build_id = {id} AND bl.approval IN ('review', 'carried')"
    )
    .select()
    .await?;
    let mut approval_of: HashMap<(String, String), (Option<i64>, Option<i64>)> = HashMap::new();
    for r in reviews {
        approval_of
            .insert((r.try_get("name")?, r.try_get("platform")?), (r.try_get("approved_by")?, r.try_get("review_id")?));
    }
    // Only what its approver may still approve here (sc-10232): a change approved by someone the project's lists now
    // leave out, or by a token that may no longer approve, waits for review in each pull request.
    let Some(project) = Project::find(project_id).await? else { return Ok(Vec::new()) };
    let mut stands: HashMap<(Option<i64>, Option<i64>), bool> = HashMap::new();
    for approval in approval_of.values().copied().chain([(None, None)]) {
        if let std::collections::hash_map::Entry::Vacant(e) = stands.entry(approval) {
            e.insert(super::approvers::approval_settles(&project, approval.0, approval.1).await?);
        }
    }
    let approval_stands = |s: &Snapshot| {
        let key = (s.name.clone(), s.platform.clone());
        stands.get(&approval_of.get(&key).copied().unwrap_or((None, None))).copied().unwrap_or(false)
    };
    // Each branch's newest pending build only (its check is the one that matters), and at most 50: this runs in the
    // review's request.
    let candidates: Vec<i64> = db::query!(
        "SELECT id FROM (SELECT DISTINCT ON (branch) id FROM builds \
           WHERE project_id = {project_id} AND name = {name} AND environment = {environment} \
             AND mode = 'ci' AND (branch <> {branch} OR id > {id}) AND state = 'completed' \
             AND review_state = 'pending' AND covered_by_build_id IS NULL \
             AND (parent_commits @> jsonb_build_array({sha}::text) OR commit_sha = {sha}) \
           ORDER BY branch, id DESC) newest \
         ORDER BY id DESC LIMIT 50"
    )
    .select()
    .await?
    .iter()
    .map(|r| r.try_get::<i64>("id"))
    .collect::<Result<_, _>>()?;
    let mut settled = Vec::new();
    for candidate in candidates {
        let done = db::transaction(async |_| {
            super::processing::lock(candidate).await?;
            let Some(mut fresh) = Build::find(candidate).await? else { return Ok(false) };
            if fresh.review_state != "pending" {
                return Ok(false);
            }
            let snapshots = super::snapshots::of_build(fresh.id).await?;
            if snapshots.iter().any(|s| s.state == "failed") {
                return Ok(false);
            }
            // Its visualci.yml item, when its settings hide more than its base's, is its own to review: the base
            // branch's approval says nothing about them (sc-11034)
            if snapshots.iter().any(|s| is_config_item(s) && is_change(s) && s.review.as_deref() != Some("approved")) {
                return Ok(false);
            }
            let open: Vec<&Snapshot> = snapshots
                .iter()
                .filter(|s| is_change(s) && !is_config_item(s) && s.review.as_deref() != Some("approved"))
                .collect();
            let same = |s: &Snapshot| {
                approved.get(&(s.name.clone(), s.platform.clone())).is_some_and(|a| {
                    if s.state == "removed" {
                        a.state == "removed"
                    } else {
                        a.state != "removed"
                            && !s.source_fingerprint.is_empty()
                            && a.source_fingerprint == s.source_fingerprint
                    }
                })
            };
            if open.is_empty() || !open.iter().all(|s| !s.sourced && same(s) && approval_stands(s)) {
                return Ok(false);
            }
            // An open comment thread blocks approving its snapshot, and an open review note on its branch every change
            // (`reviews::review`): `open_on` returns both.
            let keys: Vec<(String, String)> = open.iter().map(|s| (s.name.clone(), s.platform.clone())).collect();
            if !super::comments::open_on(fresh.project_id, &fresh.branch, &keys).await?.is_empty() {
                return Ok(false);
            }
            let mut by_approval: std::collections::BTreeMap<(Option<i64>, Option<i64>), Vec<&Snapshot>> =
                std::collections::BTreeMap::new();
            for s in &open {
                let key = (s.name.clone(), s.platform.clone());
                by_approval.entry(approval_of.get(&key).copied().unwrap_or((None, None))).or_default().push(s);
            }
            let ids: Vec<i64> = open.iter().map(|s| s.id).collect();
            db::query!("UPDATE snapshots SET review = 'approved', updated_at = now() WHERE id IN ({...ids})")
                .update()
                .await?;
            for ((approved_by, review_id), group) in by_approval {
                super::baselines::record(&fresh, &group, approved_by, review_id, "inherited").await?;
            }
            let settled = fresh.id;
            db::query!(
                "UPDATE baselines SET inherited_from_build_id = {id} \
                 WHERE build_id = {settled} AND approval = 'inherited' AND inherited_from_build_id IS NULL"
            )
            .update()
            .await?;
            let review_state = "approved".to_string();
            update!(fresh { review_state }).await?;
            Ok(true)
        })
        .await?;
        if done {
            settled.push(candidate);
        }
    }
    Ok(settled)
}

/// A base-branch build was rejected after its approval settled pull request builds ([`settle_on_approval`]): those
/// builds' `inherited` approvals are withdrawn, and so is a visualci.yml item approved as having its settings
/// (`on_main::settle_config`, `meta.on_main_build_id`), and they wait for review again. Returns their ids, for their
/// checks. So are pull request builds' changes approved as a merged pull request's (`matched::settle`: `carried`,
/// with `inherited_from_build_id`).
///
/// # Errors
/// On a database error.
pub async fn unsettle_on_rejection(build: &Build) -> laravel::Result<Vec<i64>> {
    if build.review_state != "rejected" {
        return Ok(Vec::new());
    }
    let id = build.id;
    let settled: Vec<i64> = db::query!(
        "SELECT build_id FROM baselines WHERE inherited_from_build_id = {id} AND approval IN ('inherited', 'carried') \
         UNION SELECT build_id FROM snapshots WHERE platform = 'visualci' AND review = 'approved' \
           AND meta->>'on_main_build_id' = {id}::text"
    )
    .select()
    .await?
    .iter()
    .map(|r| r.try_get::<i64>("build_id"))
    .collect::<Result<_, _>>()?;
    let mut unsettled = Vec::new();
    for settled in settled {
        db::transaction(async |_| {
            super::processing::lock(settled).await?;
            // By name and platform: a removal's row has no snapshot id.
            let rows = db::query!(
                "DELETE FROM baselines WHERE build_id = {settled} AND approval IN ('inherited', 'carried') \
                   AND inherited_from_build_id = {id} RETURNING name, platform"
            )
            .select()
            .await?;
            for r in rows {
                let (name, platform): (String, String) = (r.try_get("name")?, r.try_get("platform")?);
                db::query!(
                    "UPDATE snapshots SET review = NULL, updated_at = now() \
                     WHERE build_id = {settled} AND name = {name} AND platform = {platform}"
                )
                .update()
                .await?;
            }
            db::query!(
                "UPDATE snapshots SET review = NULL, updated_at = now(), meta = meta - 'on_main_build' - 'on_main_build_id' \
                 WHERE build_id = {settled} AND platform = 'visualci' AND review = 'approved' \
                   AND meta->>'on_main_build_id' = {id}::text"
            )
            .update()
            .await?;
            // A picture of a source that lost its approval waits again
            super::derived::apply(&Build::find_or_fail(settled).await?).await?;
            db::query!(
                "UPDATE builds SET review_state = 'pending', updated_at = now() \
                 WHERE id = {settled} AND review_state = 'approved'"
            )
            .update()
            .await?;
            Ok(())
        })
        .await?;
        unsettled.push(settled);
    }
    unsettled.sort_unstable();
    Ok(unsettled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_many_and_where() {
        let one = Inherited { build: 77, branch: "main".into(), snapshot_ids: [1].into_iter().collect() };
        assert_eq!(one.note(), "1 change is already on main and unreviewed (build #77)");
        let three = Inherited { build: 77, branch: "main".into(), snapshot_ids: [1, 2, 3].into_iter().collect() };
        assert_eq!(three.note(), "3 changes are already on main and unreviewed (build #77)");
    }
}
