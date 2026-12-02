//! Forges' webhooks, at `/webhooks/<forge>` on the API host (`/webhooks/github` for the VisualCI GitHub App,
//! `/webhooks/gitlab/<project>` for GitLab project hooks, each with its project's own URL and secret). Each forge verifies its own
//! deliveries and reads them into `ForgeEvent`s (`forge::Forge::parse_webhook`), which
//! `access::handle_event` acts on:
//!
//! - a merged pull request's approved baselines become the base branch's at the merge commit
//!   (`baselines::record_merge`), so a squash merge doesn't ask for the same approvals again;
//! - installation changes attach or detach the app's installation on linked projects, so checks stop without errors;
//! - membership changes recheck the people they name, whose access follows their repository permission.
//!
//! Every event is safe to receive twice.

use loco_rs::prelude::*;

use crate::{
    access,
    forge::{Forge, ForgeKind},
    settings::Settings,
};

#[debug_handler]
async fn webhook(
    State(ctx): State<AppContext>,
    Path(name): Path<String>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    // GitLab hooks each have their own project's URL (`gitlab_project`).
    if ForgeKind::parse(&name) == Some(ForgeKind::Gitlab) {
        return not_found();
    }
    let Some(forge) = ForgeKind::parse(&name).and_then(|k| Forge::configured(&settings, k)) else {
        return not_found();
    };
    let Some(event) = forge.parse_webhook(&headers, &body)? else {
        return not_found();
    };
    // Which delivery this is, so the logs show what a forge sent (GitHub: X-GitHub-Event and X-GitHub-Delivery).
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let kind = header("x-github-event");
    let delivery = header("x-github-delivery");
    let outcome = access::handle_event(&ctx, &forge, event).await?;
    tracing::info!(forge = name, kind, delivery, outcome = %outcome, "webhook");
    format::json(outcome)
}

/// A GitLab project hook's delivery, at its project's own URL (`/webhooks/gitlab/<project pid>`), checked against that
/// project's secret (`secrets::webhook_secret`) and the repository it links, and acted on for that project only.
/// Several organizations' projects may link one repository, and each project's admins see its secret: a delivery that
/// reached every project linking the repository would let any of them forge merges into the others. A project may be
/// on a self-managed instance, so this doesn't need VisualCI's own GitLab configured. Group hooks (membership) name no
/// project, and are left to the hourly sync.
#[debug_handler]
async fn gitlab_project(
    State(ctx): State<AppContext>,
    Path(pid): Path<uuid::Uuid>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response> {
    use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
    let settings = Settings::from_context(&ctx)?;
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let (kind, token) = (header("x-gitlab-event"), header("x-gitlab-token"));
    let refused = || Err(Error::Unauthorized("not this project's hook".into()));
    let Ok(project) = crate::models::projects::Model::find_by_pid(&ctx.db, pid).await else { return refused() };
    let Some(secret) = crate::secrets::webhook_secret(&settings, &project.pid) else { return refused() };
    if !crate::forge::gitlab::token_matches(&secret, token) {
        return refused();
    }
    let event: serde_json::Value = serde_json::from_slice(&body).map_err(|e| Error::BadRequest(e.to_string()))?;
    let named = event["project"]["web_url"].as_str().and_then(crate::forge::Repository::parse_gitlab);
    let linked = project.repository_url.as_deref().and_then(crate::forge::Repository::parse_gitlab);
    let (Some(repository), Some(linked)) = (named, linked) else { return refused() };
    if repository.url.to_lowercase() != linked.url.to_lowercase() {
        return refused();
    }
    let Some((forge, _, _)) = Forge::for_project(&ctx.db, &settings, &project).await? else { return refused() };
    let mut a = project.clone().into_active_model();
    a.forge_webhook_at = Set(Some(chrono::Utc::now().into()));
    a.update(&ctx.db).await?;
    let outcome = match crate::forge::gitlab::read_event(kind, &event)? {
        crate::forge::ForgeEvent::Merged { head, base, merge_commit, .. } => {
            let recorded =
                crate::models::baselines::record_merge(&ctx.db, project.id, &head, &base, &merge_commit).await?;
            serde_json::json!({ "recorded": recorded })
        }
        // This project only, like merges: the hook belongs to it.
        crate::forge::ForgeEvent::Closed { branch, why, .. } => {
            serde_json::json!({ "closed": crate::workers::close_branch(&ctx, project.id, &branch, why).await? })
        }
        crate::forge::ForgeEvent::Reopened { branch, .. } => {
            serde_json::json!({ "reopened": crate::workers::reopen_branch(&ctx, project.id, &branch).await? })
        }
        other => access::handle_event(&ctx, &forge, other).await?,
    };
    tracing::info!(forge = "gitlab", kind, repo = repository.path, project = %project.pid, outcome = %outcome, "webhook");
    format::json(outcome)
}

pub fn routes() -> Routes {
    Routes::new().add("/webhooks/gitlab/{project}", post(gitlab_project)).add("/webhooks/{forge}", post(webhook))
}
