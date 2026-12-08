//! A pull request closed without merging (or its branch deleted) closes its builds waiting for review; reopening it
//! brings back the newest one. Both are idempotent: forges send the same event more than once. The waiting list leaves
//! out builds a newer one replaced.

use app::domain::builds::{self, CLOSED_BRANCH_DELETED, CLOSED_PULL_REQUEST, CreateParams};
use app::models::Build;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

async fn waiting_build(project: &app::models::Project, branch: &str, commit: &str) -> laravel::Result<i64> {
    let params: CreateParams = serde_json::from_value(serde_json::json!({ "commit": commit, "branch": branch }))?;
    let build = builds::create(project, &params, None).await.map_err(|e| laravel::Error::msg(format!("{e:?}")))?;
    let id = build.id;
    db::query!("UPDATE builds SET state = 'completed', review_state = 'pending' WHERE id = {id}").update().await?;
    Ok(id)
}

#[laravel::test]
async fn closing_a_branch_closes_its_waiting_builds_and_reopening_brings_back_the_newest(
    _app: Application,
) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "docs").await?;
    let older = waiting_build(&project, "feat", "a1").await?;
    let newer = waiting_build(&project, "feat", "a2").await?;
    let other = waiting_build(&project, "main", "b1").await?;

    assert_eq!(builds::close_branch(project.id, "feat", "pull_request").await?, 2);
    assert_eq!(builds::close_branch(project.id, "feat", "pull_request").await?, 0, "a repeated event changes nothing");
    let closed = Build::find_or_fail(newer).await?;
    assert_eq!(closed.review_state, "closed");
    assert_eq!(closed.warnings, serde_json::json!([CLOSED_PULL_REQUEST]));
    assert_eq!(Build::find_or_fail(other).await?.review_state, "pending", "another branch is left alone");

    assert_eq!(builds::reopen_branch(project.id, "feat").await?, 1);
    let reopened = Build::find_or_fail(newer).await?;
    assert_eq!(reopened.review_state, "pending");
    assert_eq!(reopened.warnings, serde_json::json!([]));
    assert_eq!(Build::find_or_fail(older).await?.review_state, "closed", "the newest covers the older ones");
    assert_eq!(builds::reopen_branch(project.id, "feat").await?, 1, "the next closed one");
    assert_eq!(builds::reopen_branch(project.id, "feat").await?, 0);

    builds::close_branch(project.id, "main", "branch_deleted").await?;
    assert_eq!(Build::find_or_fail(other).await?.warnings, serde_json::json!([CLOSED_BRANCH_DELETED]));
    Ok(())
}

#[laravel::test]
async fn the_waiting_list_fills_its_limit_past_replaced_builds_and_reruns(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "docs").await?;
    let base = waiting_build(&project, "main", "b1").await?;
    // feat pushed three times, none reviewed: the two older builds no longer wait
    let mut feat = Vec::new();
    for commit in ["a1", "a2", "a3"] {
        feat.push(waiting_build(&project, "feat", commit).await?);
    }
    let newest = feat[2];
    // A rerun of the newest commit's failed jobs follows its build: it neither replaces that build nor waits itself
    let rerun = waiting_build(&project, "feat", "a3").await?;
    db::query!("UPDATE builds SET covered_by_build_id = {newest} WHERE id = {rerun}").update().await?;
    let ids = |list: Vec<Build>| list.into_iter().map(|b| b.id).collect::<Vec<_>>();
    // Read two at a time, the first pages hold only builds left out; the limit is still filled
    let waiting = builds::recent_in_state(project.id, None, true, None, 2).await?;
    assert_eq!(ids(waiting), [newest, base]);
    let one = builds::recent_in_state(project.id, None, true, None, 1).await?;
    assert_eq!(ids(one), [newest]);
    Ok(())
}
