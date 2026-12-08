//! Listeners for the domain's and the auth side's events (sc-8900).

use laravel::event::{Event, listener};

use crate::auth::sign_in::SignedUp;
use crate::models::{Organization, User};

/// A new account gets its own organization, empty until the GitHub App is set up (sc-9027).
#[listener]
pub async fn give_new_users_an_organization(event: Event<SignedUp>) -> laravel::Result<()> {
    let user = User::find_or_fail(event.user_id).await?;
    Organization::create_personal(&user).await?;
    Ok(())
}

/// A build's state, review or snapshots changed: its live streams (the build's page and its project's, the CLI's
/// `--wait`) read it again.
#[listener]
pub async fn tell_the_live_streams(event: Event<crate::events::BuildChanged>) -> laravel::Result<()> {
    let build_id = event.build_id;
    let project_id: Option<i64> =
        laravel::db::query!("SELECT project_id FROM builds WHERE id = {build_id}").scalar().await?;
    if let Some(project_id) = project_id {
        crate::live::tell(project_id, Some(build_id)).await;
    }
    Ok(())
}

/// A build changed: the empty builds that follow it (reruns of only the failed jobs, `domain::reruns`) take its result.
#[listener]
pub async fn update_the_builds_that_follow_it(event: Event<crate::events::BuildChanged>) -> laravel::Result<()> {
    Box::pin(crate::domain::reruns::update_followers(event.build_id)).await?;
    // And the later subset builds of its branch waiting for it to conclude (sc-9763).
    Box::pin(crate::domain::reruns::wake_waiting(event.build_id)).await?;
    Ok(())
}

/// A default-branch CI build changed: Cloudflare's copies of the gallery URLs it touches are purged in the background,
/// when purges are configured.
#[listener]
pub async fn purge_the_gallery(event: Event<crate::events::BuildChanged>) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let Some(build) = crate::models::Build::find(event.build_id).await? else { return Ok(()) };
    if build.mode != "ci" {
        return Ok(());
    }
    crate::jobs::purge_gallery::PurgeGallery { build_id: Some(build.id), project_id: None, urls: vec![] }
        .dispatch()
        .await?;
    Ok(())
}

/// A default-branch CI build changed what a gallery may publish: its thumbnails are made (and those of screenshots it
/// no longer publishes deleted) in the background.
#[listener]
pub async fn sync_the_gallery_thumbnails(event: Event<crate::events::BuildChanged>) -> laravel::Result<()> {
    let Some(build) = crate::models::Build::find(event.build_id).await? else { return Ok(()) };
    if build.mode != "ci" {
        return Ok(());
    }
    let Some(project) = crate::models::Project::find(build.project_id).await? else { return Ok(()) };
    if build.branch != project.default_branch {
        return Ok(());
    }
    let project_id = project.id;
    let has_thumbs: Option<i64> =
        laravel::db::query!("SELECT 1::BIGINT FROM gallery_thumbnails WHERE project_id = {project_id} LIMIT 1")
            .scalar()
            .await?;
    if project.gallery_enabled || has_thumbs.is_some() {
        crate::jobs::gallery_thumbs::SyncGalleryThumbs { project_id: project.id }.dispatch().await?;
    }
    Ok(())
}

/// A pull request merged: its approvals become the base branch's at the merge commit, and its branch's builds still
/// waiting for review close. A delivery the forge sends twice records and closes nothing new the second time.
#[listener]
pub async fn record_merged_approvals(event: Event<crate::forge::events::PullRequestMerged>) -> laravel::Result<()> {
    let recorded = crate::domain::baselines::record_merge(
        event.project_id,
        &event.head,
        &event.base,
        &event.merge_commit,
        event.head_sha.as_deref(),
    )
    .await?;
    // Its builds still waiting stop waiting, though the branch may live on: the base branch's build shows what merged
    let closed = crate::domain::builds::close_branch(event.project_id, &event.head, "merged").await?;
    tracing::info!(project = event.project_id, head = %event.head, base = %event.base, recorded, closed, "pull request merged");
    Ok(())
}

/// A pull request closed without merging, or its branch deleted: the branch's builds waiting for review stop waiting.
#[listener]
pub async fn close_the_branchs_builds(event: Event<crate::forge::events::BranchClosed>) -> laravel::Result<()> {
    let closed = crate::domain::builds::close_branch(event.project_id, &event.branch, &event.why).await?;
    tracing::info!(project = event.project_id, branch = %event.branch, why = %event.why, closed, "branch closed");
    Ok(())
}

/// A closed pull request reopened: its branch's newest closed build waits for review again.
#[listener]
pub async fn reopen_the_branchs_builds(event: Event<crate::forge::events::BranchReopened>) -> laravel::Result<()> {
    let reopened = crate::domain::builds::reopen_branch(event.project_id, &event.branch).await?;
    tracing::info!(project = event.project_id, branch = %event.branch, reopened, "branch reopened");
    Ok(())
}
