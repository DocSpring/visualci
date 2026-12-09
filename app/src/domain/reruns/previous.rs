//! The branch's previous build of a suite: what a skipped or subset build follows, or carries unreviewed changes from.

use laravel::db;

use crate::models::Build;

/// The branch's newest earlier CI build of the build's project, suite and environment that was finalized (processing,
/// completed or failed), at the build's commit or one of its ancestors; the build it follows, when it follows one.
///
/// Only the build's own history counts (`parent_commits`): a build from before a rebase or a force-push isn't in it,
/// and carrying what that build changed showed the old branch's versions against a baseline that had moved on (a
/// skipped Jest suite carried four stale changes from a pre-rebase build, 9 Dec 2026). A build sent no history (a
/// shallow clone: none, or the CLI says the clone was shallow) can't tell, and takes the newest, as before. With
/// `any_commit`, the newest whatever its commit.
pub(super) async fn previous_on_branch(
    build: &Build,
    states: &[&str],
    any_commit: bool,
) -> laravel::Result<Option<Build>> {
    let (id, project_id, name, environment, branch) =
        (build.id, build.project_id, build.name.as_str(), build.environment.as_str(), build.branch.as_str());
    let states: Vec<String> = states.iter().map(ToString::to_string).collect();
    let found: Option<Build> = db::query!(
        "SELECT b.* FROM builds b, builds me WHERE me.id = {id} AND b.project_id = {project_id} AND b.name = {name} \
           AND b.environment = {environment} AND b.branch = {branch} AND b.mode = 'ci' AND b.id < {id} \
           AND b.state IN ({...states}) \
           AND ({any_commit} OR me.history_shallow OR jsonb_array_length(me.parent_commits) = 0 \
             OR b.commit_sha = me.commit_sha \
             OR me.parent_commits @> jsonb_build_array(b.commit_sha)) \
         ORDER BY b.id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    match found {
        Some(Build { covered_by_build_id: Some(root), .. }) => Build::find(root).await,
        other => Ok(other),
    }
}

/// The branch's previous build of the build's suite: its newest earlier CI build of the same project, suite,
/// environment and branch, at the build's commit or one of its ancestors (as [`previous_on_branch`]), that was
/// finalized (processing, completed or failed) or, still receiving or failed before it was finalized, was sent
/// snapshots (one sent nothing has nothing to review); the build it follows, when it follows one. With `any_commit`,
/// the newest whatever its commit: what [`left_out`] compares with.
pub(super) async fn branch_previous(build: &Build, any_commit: bool) -> laravel::Result<Option<Build>> {
    let (id, project_id, name, environment, branch) =
        (build.id, build.project_id, build.name.as_str(), build.environment.as_str(), build.branch.as_str());
    let found: Option<Build> = db::query!(
        "SELECT b.* FROM builds b, builds me WHERE me.id = {id} AND b.project_id = {project_id} AND b.name = {name} \
           AND b.environment = {environment} AND b.branch = {branch} AND b.mode = 'ci' AND b.id < {id} \
           AND ({any_commit} OR me.history_shallow OR jsonb_array_length(me.parent_commits) = 0 \
             OR b.commit_sha = me.commit_sha OR me.parent_commits @> jsonb_build_array(b.commit_sha)) \
           AND (b.state IN ('processing', 'completed') OR (b.state = 'failed' AND b.finalized_at IS NOT NULL) \
             OR (b.state IN ('receiving', 'failed') \
               AND EXISTS (SELECT 1 FROM snapshots s WHERE s.build_id = b.id AND NOT s.carried_forward \
                 AND s.state <> 'removed' AND s.platform <> 'visualci'))) \
         ORDER BY b.id DESC LIMIT 1"
    )
    .select_one_as()
    .await?;
    match found {
        Some(Build { covered_by_build_id: Some(root), .. }) => Build::find(root).await,
        other => Ok(other),
    }
}

/// The branch's newest previous build of the suite ([`branch_previous`], finished or not) when it isn't the one in the
/// build's history: a build from before a rebase or a force-push, or past what the history the CLI sent reaches. Its
/// versions aren't carried (they may be the old branch's), but what it changed may still be in the code (a CI that
/// skips by an inputs hash skips a rebased branch whose change is unchanged): `held` decides whether the build waits.
pub(super) async fn left_out(build: &Build) -> laravel::Result<Option<Build>> {
    let Some(newest) = branch_previous(build, true).await? else { return Ok(None) };
    let in_history = branch_previous(build, false).await?;
    Ok((in_history.map(|b| b.id) != Some(newest.id)).then_some(newest))
}
