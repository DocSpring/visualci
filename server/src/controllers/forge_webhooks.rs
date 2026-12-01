//! Forges' webhooks, at `/webhooks/<forge>` on the API host (`/webhooks/github` for the VisualCI GitHub App,
//! `/webhooks/gitlab` for GitLab project hooks, each with its project's own secret). Each forge verifies its own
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
    // GitLab hooks are checked per project, and a project may be on a self-managed instance, so they don't need
    // VisualCI's own GitLab configured.
    if ForgeKind::parse(&name) == Some(ForgeKind::Gitlab) {
        return gitlab(&ctx, &settings, &headers, &body).await;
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

/// A GitLab project hook's delivery. Each linked project's hook has its own secret (`secrets::webhook_secret`), so
/// the delivery is checked against the projects linked to the repository it names; a delivery that matches none is
/// refused. Group hooks (membership) name no project, and are left to the hourly sync.
async fn gitlab(
    ctx: &AppContext,
    settings: &Settings,
    headers: &axum::http::HeaderMap,
    body: &[u8],
) -> Result<Response> {
    use sea_orm::{ActiveModelTrait, IntoActiveModel, Set};
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let (kind, token) = (header("x-gitlab-event"), header("x-gitlab-token"));
    let event: serde_json::Value = serde_json::from_slice(body).map_err(|e| Error::BadRequest(e.to_string()))?;
    let Some(repository) = event["project"]["web_url"].as_str().and_then(crate::forge::Repository::parse_gitlab) else {
        return Err(Error::Unauthorized("not a project hook VisualCI added".into()));
    };
    let mut forge = None;
    for project in access::linked(&ctx.db, &repository).await? {
        let Some(secret) = crate::secrets::webhook_secret(settings, &project.pid) else { continue };
        if crate::forge::gitlab::token_matches(&secret, token) {
            if forge.is_none() {
                forge = Forge::for_project(&ctx.db, settings, &project).await?.map(|(f, _, _)| f);
            }
            let mut a = project.into_active_model();
            a.forge_webhook_at = Set(Some(chrono::Utc::now().into()));
            a.update(&ctx.db).await?;
        }
    }
    let Some(forge) = forge else {
        return Err(Error::Unauthorized("bad token".into()));
    };
    let outcome = access::handle_event(ctx, &forge, crate::forge::gitlab::read_event(kind, &event)?).await?;
    tracing::info!(forge = "gitlab", kind, repo = repository.path, outcome = %outcome, "webhook");
    format::json(outcome)
}

pub fn routes() -> Routes {
    Routes::new().add("/webhooks/{forge}", post(webhook))
}
