//! A suite's first build, approved as it was sent.

use laravel::db;

use crate::models::Build;

/// Whether a CI build with nothing at all to compare against (`has_base` false: no anchor and no approval on its
/// branch, its base branch or the default branch) is approved as it is, as the suite's first: on the default branch,
/// or a pull request's first build on its branch. There's no change to review, only what it sent. A pull request's
/// approvals reach the base branch when it merges (`baselines::record_merge`), so the base branch's first build
/// compares with them (antvis/l7's first build, a pull request into a branch with no builds, waited on a review of 18
/// new snapshots, 11 Dec 2026). A later build on the branch with nothing to compare (a rerun beside a build waiting
/// for review) waits, as does a push to another branch; a fork pull request's build always waits for a person
/// (`conclude`). A local run's changes always wait for review: approving one sets the baseline for its branch and
/// environment.
///
/// # Errors
/// On a database error.
pub(super) async fn approved_as_sent(build: &Build, default_branch: &str, has_base: bool) -> laravel::Result<bool> {
    if build.mode != "ci" || has_base {
        return Ok(false);
    }
    if build.branch == default_branch {
        return Ok(true);
    }
    if build.pr_number.is_none() {
        return Ok(false);
    }
    let (project_id, name, environment, branch, id) =
        (build.project_id, build.name.as_str(), build.environment.as_str(), build.branch.as_str(), build.id);
    let earlier: Option<i32> = db::query!(
        "SELECT 1 FROM builds WHERE project_id = {project_id} AND name = {name} AND environment = {environment} \
           AND branch = {branch} AND mode = 'ci' AND id < {id} LIMIT 1"
    )
    .scalar()
    .await?;
    Ok(earlier.is_none())
}
