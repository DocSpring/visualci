//! GitHub's webhook for the VisualCI GitHub App, at `/webhooks/github` on the API host.
//!
//! - `pull_request` closed and merged: the pull request's approved baselines become the base branch's at the merge
//!   commit (`baselines::record_merge`), so a squash merge doesn't ask for the same approvals again.
//! - `installation` and `installation_repositories`: a project linked to a repository follows the app's installation
//!   on it, gaining it when the app is installed on the repository and losing it when it's removed, so checks stop
//!   without errors.
//!
//! Every delivery is signed with the app's webhook secret (`X-Hub-Signature-256`), and every event is safe to receive
//! twice.

use hmac::{Hmac, Mac};
use loco_rs::prelude::*;
use serde_json::Value;
use sha2::Sha256;

use crate::{
    models::{_entities::projects, baselines},
    settings::Settings,
};

/// `sha256=<hex hmac of the body>`, compared in constant time.
fn signed(secret: &str, header: &str, body: &[u8]) -> bool {
    let Some(hex_sig) = header.strip_prefix("sha256=") else { return false };
    let Ok(sig) = hex::decode(hex_sig) else { return false };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else { return false };
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

/// Projects linked to a repository (`owner/name`, any case).
async fn linked(ctx: &AppContext, repo: &str) -> Result<Vec<projects::Model>> {
    Ok(projects::Entity::find()
        .filter(sea_orm::sea_query::Expr::cust_with_values("lower(github_repo) = $1", [repo.to_lowercase()]))
        .all(&ctx.db)
        .await?)
}

async fn set_installation(
    ctx: &AppContext,
    repos: &[Value],
    installation: Option<i64>,
    only_from: Option<i64>,
) -> Result<usize> {
    let mut changed = 0;
    for repo in repos.iter().filter_map(|r| r["full_name"].as_str()) {
        for project in linked(ctx, repo).await? {
            if only_from.is_some_and(|id| project.github_installation_id != Some(id))
                || project.github_installation_id == installation
            {
                continue;
            }
            let mut a = project.into_active_model();
            a.github_installation_id = Set(installation);
            a.update(&ctx.db).await?;
            changed += 1;
        }
    }
    Ok(changed)
}

#[debug_handler]
async fn webhook(
    State(ctx): State<AppContext>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let Some(secret) = settings.github.as_ref().and_then(|g| g.webhook_secret.clone()) else {
        return not_found();
    };
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    if !signed(&secret, &header("x-hub-signature-256"), &body) {
        return unauthorized("bad signature");
    }
    let event: Value = serde_json::from_slice(&body).map_err(|e| Error::BadRequest(e.to_string()))?;
    let action = event["action"].as_str().unwrap_or_default();
    let installation = event["installation"]["id"].as_i64();
    let result = match (header("x-github-event").as_str(), action) {
        ("pull_request", "closed") if event["pull_request"]["merged"] == true => {
            let pr = &event["pull_request"];
            let (Some(repo), Some(head), Some(base), Some(merge)) = (
                event["repository"]["full_name"].as_str(),
                pr["head"]["ref"].as_str(),
                pr["base"]["ref"].as_str(),
                pr["merge_commit_sha"].as_str(),
            ) else {
                return bad_request("a merged pull request without its branches or merge commit");
            };
            let mut recorded = 0;
            for project in linked(&ctx, repo).await? {
                recorded += baselines::record_merge(&ctx.db, project.id, head, base, merge).await?;
            }
            tracing::info!(repo, head, base, merge, recorded, "pull request merged");
            serde_json::json!({ "recorded": recorded })
        }
        ("installation", "created") => {
            let n = set_installation(
                &ctx,
                event["repositories"].as_array().map_or(&[][..], Vec::as_slice),
                installation,
                None,
            )
            .await?;
            serde_json::json!({ "linked": n })
        }
        ("installation", "deleted") => {
            let n = set_installation(
                &ctx,
                event["repositories"].as_array().map_or(&[][..], Vec::as_slice),
                None,
                installation,
            )
            .await?;
            serde_json::json!({ "unlinked": n })
        }
        ("installation_repositories", "added") => {
            let n = set_installation(
                &ctx,
                event["repositories_added"].as_array().map_or(&[][..], Vec::as_slice),
                installation,
                None,
            )
            .await?;
            serde_json::json!({ "linked": n })
        }
        ("installation_repositories", "removed") => {
            let n = set_installation(
                &ctx,
                event["repositories_removed"].as_array().map_or(&[][..], Vec::as_slice),
                None,
                installation,
            )
            .await?;
            serde_json::json!({ "unlinked": n })
        }
        _ => serde_json::json!({ "ignored": true }),
    };
    format::json(result)
}

pub fn routes() -> Routes {
    Routes::new().add("/webhooks/github", post(webhook))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_githubs_signature() {
        let mut mac = Hmac::<Sha256>::new_from_slice(b"secret").unwrap();
        mac.update(b"{}");
        let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
        assert!(signed("secret", &sig, b"{}"));
        assert!(!signed("other", &sig, b"{}"));
        assert!(!signed("secret", &sig, b"{ }"));
        assert!(!signed("secret", "sha1=00", b"{}"));
    }
}
