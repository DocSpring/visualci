//! The forge's events reach the domain through listeners (subdomains' webhooks dispatch them, one per linked project):
//! a merged pull request's approvals become the base branch's and its waiting builds close, and closing or reopening a branch closes or brings back
//! its builds waiting for review. A forge may deliver an event twice, so each is idempotent.

use app::domain::builds::{self, CreateParams};
use app::forge::events::{BranchClosed, BranchReopened, PullRequestMerged};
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
async fn a_merged_pull_request_hands_its_approvals_to_the_base_branch(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "docs").await?;
    let build = waiting_build(&project, "feat", &"a".repeat(40)).await?;
    let on_base = waiting_build(&project, "main", &"c".repeat(40)).await?;
    let project_id = project.id;
    db::query!(
        "INSERT INTO baselines (project_id, build_name, name, platform, environment, branch, commit_sha, build_id, \
           approval, mode, created_at) \
         VALUES ({project_id}, 'default', 'invoice', '', '', 'feat', 'aaaa', {build}, 'review', 'ci', now())"
    )
    .insert()
    .await?;
    let merge = PullRequestMerged {
        project_id,
        head: "feat".into(),
        base: "main".into(),
        merge_commit: "m1".into(),
        head_sha: Some("aaaa".into()),
    };
    merge.clone().dispatch().await?;
    merge.dispatch().await?;
    let on_main: i64 = db::query!(
        "SELECT COUNT(*) FROM baselines WHERE project_id = {project_id} AND branch = 'main' AND commit_sha = 'm1' \
           AND approval = 'merged'"
    )
    .scalar()
    .await?
    .unwrap_or_default();
    assert_eq!(on_main, 1, "the approval moved to main once, however often the event came");
    // The pull request's build still waiting stops waiting, though its branch lives on; the base branch's is left be
    let closed = Build::find_or_fail(build).await?;
    assert_eq!(
        (closed.review_state.as_str(), closed.warnings.clone()),
        ("closed", serde_json::json!([builds::CLOSED_MERGED]))
    );
    assert_eq!(Build::find_or_fail(on_base).await?.review_state, "pending");
    Ok(())
}

#[laravel::test]
async fn closing_and_reopening_a_branch_closes_and_brings_back_its_builds(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "docs").await?;
    let id = waiting_build(&project, "feat", &"b".repeat(40)).await?;
    let closed = BranchClosed { project_id: project.id, branch: "feat".into(), why: "pull_request".into() };
    closed.clone().dispatch().await?;
    closed.dispatch().await?;
    assert_eq!(Build::find_or_fail(id).await?.review_state, "closed");
    BranchReopened { project_id: project.id, branch: "feat".into() }.dispatch().await?;
    assert_eq!(Build::find_or_fail(id).await?.review_state, "pending");
    Ok(())
}
