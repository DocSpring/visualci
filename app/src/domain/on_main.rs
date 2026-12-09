//! A pull request build's changes that its base branch already has: the build was compared with the base branch as it
//! was when the branch left it, and the base branch approved the same versions since. Rebasing drops them. Four of
//! VisualCI's own pull request builds showed 60 to 76 such changes in one day, among the few of their own (9 Dec 2026).
//! A hint for the reviewer, counted apart from the pull request's own changes: it approves nothing.

use std::collections::HashMap;

use laravel::db;

use super::baselines::base_branch;
use crate::models::{Build, Project};

/// The base branch's build that already has a change: the newest approved CI build of the suite there.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct OnMain {
    pub branch: String,
    pub build: i32,
}

impl OnMain {
    /// "Already on main (build #3768): rebase to drop it", the words on the snapshot's row and in `get_build`.
    #[must_use]
    pub fn label(&self) -> String {
        format!("Already on {} (build #{}): rebase to drop it", self.branch, self.build)
    }

    /// The build's line, for its page and check: "12 of these changes are already on main (build #3768): rebase to
    /// drop them."
    #[must_use]
    pub fn line(&self, count: usize, changes: usize) -> String {
        match (count, changes) {
            (1, 1) => format!("This change is already on {} (build #{}): rebase to drop it.", self.branch, self.build),
            (1, _) => {
                format!("1 of these changes is already on {} (build #{}): rebase to drop it.", self.branch, self.build)
            }
            (n, c) if n == c => {
                format!(
                    "These {n} changes are already on {} (build #{}): rebase to drop them.",
                    self.branch, self.build
                )
            }
            (n, _) => format!(
                "{n} of these changes are already on {} (build #{}): rebase to drop them.",
                self.branch, self.build
            ),
        }
    }
}

/// The build's changes (changed, added or removed snapshots) that the base branch's newest approved build already has
/// (the same content, by fingerprint, or the same removal), by snapshot id. Empty for a build on its base branch, one
/// that isn't a completed CI build, or when the base branch's newest approved build is the one it was compared with.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build) -> laravel::Result<HashMap<i64, OnMain>> {
    if build.mode != "ci" || build.state != "completed" {
        return Ok(HashMap::new());
    }
    let Some(project) = Project::find(build.project_id).await? else { return Ok(HashMap::new()) };
    let branch = base_branch(build, &project);
    if build.branch == branch {
        return Ok(HashMap::new());
    }
    let (project_id, name, environment) = (build.project_id, build.name.as_str(), build.environment.as_str());
    let newest: Option<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND environment = {environment} \
           AND mode = 'ci' AND state = 'completed' AND branch = {branch} AND covered_by_build_id IS NULL \
           AND review_state IN ('approved', 'auto_approved') ORDER BY id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some(newest) = newest.filter(|n| Some(n.id) != build.base_build_id) else { return Ok(HashMap::new()) };
    let (id, main_id) = (build.id, newest.id);
    let ids: Vec<i64> = db::query!(
        "SELECT s.id FROM effective_snapshots s \
         LEFT JOIN effective_snapshots m ON m.build_id = {main_id} AND m.name = s.name AND m.platform = s.platform \
           AND m.state <> 'removed' \
         WHERE s.build_id = {id} \
           AND ((s.state IN ('changed', 'added') AND s.source_fingerprint <> '' \
                 AND m.source_fingerprint = s.source_fingerprint) \
             OR (s.state = 'removed' AND m.id IS NULL))"
    )
    .select_as()
    .await?;
    let on = OnMain { branch: branch.to_string(), build: newest.number };
    Ok(ids.into_iter().map(|i| (i, on.clone())).collect())
}

/// The build's line ("12 of these changes are already on main (build #3768): rebase to drop them."), or `None`.
///
/// # Errors
/// On a database error.
pub async fn summary(build: &Build) -> laravel::Result<Option<String>> {
    let found = of_build(build).await?;
    let Some(on) = found.values().next() else { return Ok(None) };
    let changes = super::snapshots::of_build(build.id)
        .await?
        .iter()
        .filter(|s| super::snapshots::is_change(s) && s.platform != super::snapshots::CONFIG_PLATFORM)
        .count();
    Ok(Some(on.line(found.len(), changes.max(found.len()))))
}
