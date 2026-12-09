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
    /// "Already on main (build #3768)", the snapshot's row label on the build page (its group's (?) says what to do).
    #[must_use]
    pub fn label(&self) -> String {
        format!("Already on {} (build #{})", self.branch, self.build)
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

/// The build's changes (changed, added or removed snapshots) that the base branch already had when the build came in:
/// its newest approved CI build then, older than this one and not built on this build's commit (a merged pull
/// request's own builds aren't measured against its merge), has the same content (by fingerprint) or the same removal,
/// and what the change was compared with isn't this branch's own version (a base branch build's, or a merged pull
/// request's or its queue build's that the base branch took): a change over the pull request's own earlier approved
/// version, a revert, is its own. Empty for a
/// build on its base branch, a merge queue build (it can't be rebased), and one that isn't a completed CI build.
///
/// # Errors
/// On a database error.
pub async fn of_build(build: &Build) -> laravel::Result<HashMap<i64, OnMain>> {
    if build.mode != "ci" || build.state != "completed" || super::merge_queue::queue_base(&build.branch).is_some() {
        return Ok(HashMap::new());
    }
    let Some(project) = Project::find(build.project_id).await? else { return Ok(HashMap::new()) };
    let branch = base_branch(build, &project);
    if build.branch == branch {
        return Ok(HashMap::new());
    }
    let (project_id, name, environment) = (build.project_id, build.name.as_str(), build.environment.as_str());
    let (id, commit) = (build.id, build.commit_sha.as_str());
    let newest: Option<Build> = db::query!(
        "SELECT * FROM builds WHERE project_id = {project_id} AND name = {name} AND environment = {environment} \
           AND mode = 'ci' AND state = 'completed' AND branch = {branch} AND covered_by_build_id IS NULL \
           AND review_state IN ('approved', 'auto_approved') AND id < {id} AND commit_sha <> {commit} \
           AND NOT parent_commits @> jsonb_build_array({commit}::text) ORDER BY id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    let Some(newest) = newest.filter(|n| Some(n.id) != build.base_build_id) else { return Ok(HashMap::new()) };
    let (main_id, own, config) = (newest.id, build.branch.as_str(), super::snapshots::CONFIG_PLATFORM);
    // What each change was compared with: a version from anywhere but this branch, which main has since replaced. Main's
    // version of a snapshot a merged pull request changed is that pull request's own, or its merge queue build's
    // (`baselines::record_merge`): build #3903's 8 settings changes were compared with #575's queue build 3838, and
    // only its 8 added snapshots were counted (9 Dec 2026). A change over this branch's own earlier version, a revert,
    // is its own.
    let ids: Vec<i64> = db::query!(
        "SELECT s.id FROM effective_snapshots s \
         LEFT JOIN snapshots bs ON bs.id = s.base_snapshot_id \
         LEFT JOIN builds bb ON bb.id = bs.build_id \
         LEFT JOIN effective_snapshots m ON m.build_id = {main_id} AND m.name = s.name AND m.platform = s.platform \
           AND m.state <> 'removed' \
         WHERE s.build_id = {id} AND s.platform <> {config} \
           AND (bb.branch <> {own} OR (s.state = 'added' AND bs.id IS NULL)) \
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
    line(build, &of_build(build).await?).await
}

/// [`summary`] from what [`of_build`] found, for a caller that has it already.
///
/// # Errors
/// On a database error.
pub async fn line(build: &Build, found: &HashMap<i64, OnMain>) -> laravel::Result<Option<String>> {
    let Some(on) = found.values().next() else { return Ok(None) };
    let changes = super::snapshots::of_build(build.id)
        .await?
        .iter()
        .filter(|s| super::snapshots::is_change(s) && s.platform != super::snapshots::CONFIG_PLATFORM)
        .count();
    Ok(Some(on.line(found.len(), changes.max(found.len()))))
}
