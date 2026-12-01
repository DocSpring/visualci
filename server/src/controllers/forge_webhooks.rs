//! Forges' webhooks, at `/webhooks/<forge>` on the API host (`/webhooks/github` for the VisualCI GitHub App). Each
//! forge verifies its own deliveries and reads them into `ForgeEvent`s (`forge::Forge::parse_webhook`), which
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

pub fn routes() -> Routes {
    Routes::new().add("/webhooks/{forge}", post(webhook))
}
