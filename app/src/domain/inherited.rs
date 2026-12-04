//! Changes a pull request build only inherited from its base branch. When the base branch's newest build on the PR's
//! history (the default branch's, unless the PR names another base) is still waiting for review, its changes aren't
//! baselines yet, and the PR build compares with the approved build underneath it, so every PR build made after it
//! shows them again: a reviewer can't tell the PR's own changes from main's backlog (2 Dec 2026, PR 3:
//! 98 changes, none of them the PR's). A PR build's change that's exactly the base build's unreviewed change (the same
//! snapshot, the same new content) is marked inherited, and the build says "N changes are already on main and
//! unreviewed (build #X)". Approval and the check still go by approved baselines: this only says where a change came
//! from.

use std::collections::{HashMap, HashSet};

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
    // whatever was approved since.
    if let Some(anchor) = match build.base_build_id {
        Some(id) => Build::find(id).await?,
        None => None,
    } {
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
