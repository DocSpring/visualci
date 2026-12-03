//! Changes a pull request build only inherited from its base branch. When the default branch's newest build (the one a
//! PR build is compared on top of) is still waiting for review, its changes aren't baselines yet, so every PR build
//! made after it shows them again: a reviewer can't tell the PR's own changes from main's backlog (2 Dec 2026, PR 3:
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

/// The build's changes that are its base build's unreviewed changes, when its base is an unreviewed build of the
/// default branch and this build isn't on that branch. `None` when there are none.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build, project: &Project) -> laravel::Result<Option<Inherited>> {
    if build.branch == project.default_branch {
        return Ok(None);
    }
    let Some(base_id) = build.base_build_id else { return Ok(None) };
    let Some(base) = Build::find(base_id).await? else { return Ok(None) };
    if base.branch != project.default_branch || base.review_state != "pending" {
        return Ok(None);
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
