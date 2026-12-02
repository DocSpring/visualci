pub mod forge_check;
pub mod gallery_purge;
pub mod notify_feedback;
pub mod notify_signups;
pub mod pr_comment;
pub mod process_build;

use loco_rs::prelude::*;

/// Expire the builds (of one project, or all) that stopped arriving (`builds::Model::expire_abandoned`): a failed CI
/// build's check says why, and a finished local build is compared like a finalized one (or stops, out of credits).
/// Returns how many it expired.
///
/// # Errors
/// On a database or queue error.
pub async fn expire_abandoned(ctx: &AppContext, project_id: Option<i64>) -> Result<usize> {
    let expired = crate::models::builds::Model::expire_abandoned(&ctx.db, project_id).await?;
    for id in &expired.failed {
        build_changed(ctx, *id).await?;
    }
    for id in &expired.finished {
        let build = crate::models::builds::Model::find_by_id(&ctx.db, *id).await?.stop_if_out_of_credits(ctx).await?;
        if build.state == "processing" {
            process_build::ProcessBuildWorker::perform_later(
                ctx,
                process_build::ProcessBuildWorkerArgs { build_id: *id },
            )
            .await?;
        } else {
            build_changed(ctx, *id).await?;
        }
    }
    Ok(expired.failed.len() + expired.finished.len())
}

/// A build's state changed (processed, reviewed, superseded): update its check and pull request comment on the forge,
/// and purge the public gallery's cached copies it makes stale.
///
/// # Errors
/// When a job can't be queued.
pub async fn build_changed(ctx: &AppContext, build_id: i64) -> Result<()> {
    forge_check::CheckWorker::perform_later(ctx, forge_check::CheckWorkerArgs { build_id }).await?;
    gallery_purge::GalleryPurgeWorker::perform_later(
        ctx,
        gallery_purge::GalleryPurgeWorkerArgs { build_id: Some(build_id), urls: vec![] },
    )
    .await?;
    pr_comment::PrCommentWorker::perform_later(ctx, pr_comment::PrCommentWorkerArgs { build_id }).await?;
    Ok(())
}
