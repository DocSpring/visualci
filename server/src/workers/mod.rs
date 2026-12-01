pub mod forge_check;
pub mod gallery_purge;
pub mod notify_feedback;
pub mod notify_signups;
pub mod pr_comment;
pub mod process_build;

use loco_rs::prelude::*;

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
