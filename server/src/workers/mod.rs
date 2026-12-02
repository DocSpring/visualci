pub mod build_download;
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

/// A branch's pull request closed without merging, or the branch deleted: its builds waiting for review in this project
/// stop waiting, and their checks and pull request comment say so. Returns how many.
///
/// # Errors
/// On a database or queue error.
pub async fn close_branch(ctx: &AppContext, project_id: i64, branch: &str, why: &str) -> Result<usize> {
    let ids = crate::models::builds::Model::close_waiting(&ctx.db, project_id, branch, why).await?;
    for id in &ids {
        build_changed(ctx, *id).await?;
    }
    Ok(ids.len())
}

/// Builds waiting for review on branches that no longer exist (deleted without a pull request, which the forge doesn't
/// tell VisualCI about): asked of the forge by the hourly sync, each branch with builds waiting at most once a day and
/// at most `limit` branches a run, and their builds closed. Fork branches (`owner:branch`) aren't asked. Returns how
/// many builds it closed.
///
/// # Errors
/// On a database error. A forge that can't be asked is skipped (and asked again the next day).
pub async fn close_deleted_branches(ctx: &AppContext, limit: i64) -> Result<usize> {
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    let settings = crate::settings::Settings::from_context(ctx)?;
    let rows = ctx
        .db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT DISTINCT b.project_id, b.branch FROM builds b \
             LEFT JOIN branch_checks c ON c.project_id = b.project_id AND c.branch = b.branch \
             WHERE b.review_state = 'pending' AND b.mode = 'ci' AND b.branch <> '' AND position(':' in b.branch) = 0 \
               AND (c.checked_at IS NULL OR c.checked_at < now() - interval '1 day') \
             ORDER BY b.project_id, b.branch LIMIT $1",
            [limit.into()],
        ))
        .await?;
    let mut closed = 0;
    for row in rows {
        let (project_id, branch): (i64, String) = (row.try_get("", "project_id")?, row.try_get("", "branch")?);
        let project = crate::models::projects::Model::find_by_id(&ctx.db, project_id).await?;
        let Some((forge, repository, installation)) =
            crate::forge::Forge::for_project(&ctx.db, &settings, &project).await?
        else {
            continue;
        };
        match forge.branch_exists(&repository, &installation, &branch).await {
            Ok(Some(false)) => closed += close_branch(ctx, project_id, &branch, "branch_deleted").await?,
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, repo = repository.path, branch, "asking whether a branch exists");
                continue;
            }
        }
        ctx.db
            .execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "INSERT INTO branch_checks (project_id, branch) VALUES ($1, $2) \
                 ON CONFLICT (project_id, branch) DO UPDATE SET checked_at = now()",
                [project_id.into(), branch.into()],
            ))
            .await?;
    }
    Ok(closed)
}

/// A closed pull request reopened: its branch's newest closed build waits for review again. Returns how many (0 or 1).
///
/// # Errors
/// On a database or queue error.
pub async fn reopen_branch(ctx: &AppContext, project_id: i64, branch: &str) -> Result<usize> {
    let id = crate::models::builds::Model::reopen_latest(&ctx.db, project_id, branch).await?;
    if let Some(id) = id {
        build_changed(ctx, id).await?;
    }
    Ok(usize::from(id.is_some()))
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
