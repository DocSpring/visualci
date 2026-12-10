//! `POST /api/v1/builds/fork`: a build from a fork pull request's GitHub Actions run, which has no token
//! (`forge::fork_uploads`, sc-12111). GitHub confirms the run's claims; the build is a pull request build of the
//! pull request's head, with the base branch's settings, and the answer carries a token for that build's uploads alone.

use axum::response::Response;
use laravel::db;
use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use super::ApiError;
use super::builds::{BuildResponse, respond};
use crate::domain::builds::{self as domain, CreateParams};
use crate::forge::fork_uploads::{self, Claim};
use crate::models::{Build, Organization};

/// The warning every fork build carries, on its page and in the CLI.
pub const SETTINGS_WARNING: &str = "Fork pull request: the base branch's settings apply, and this pull request's \
                                    visualci.yml was set aside";

pub fn routes(route: &mut Router) {
    route.post("/v1/builds/fork", create);
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForkCreate {
    pub fork: Claim,
    pub build: CreateParams,
}

#[derive(Debug, Serialize)]
struct ForkBuildResponse {
    #[serde(flatten)]
    build: BuildResponse,
    /// The bearer token for this build's uploads, finalize and status, for [`fork_uploads::TOKEN_HOURS`] hours.
    upload_token: String,
}

/// Count one more against `key` this hour: `false` once it's past `limit`.
async fn within(key: &str, limit: u32) -> Result<bool, ApiError> {
    use laravel::time::ToSpan;
    let hour = laravel::now().timestamp().as_second().div_euclid(3600);
    let n = laravel::cache::increment_or_add(&format!("fork-builds:{key}:{hour}"), 1, 2.hours()).await?;
    Ok(n <= i64::from(limit))
}

fn too_many(what: &str) -> ApiError {
    let seconds = 3600 - laravel::now().timestamp().as_second().rem_euclid(3600);
    ApiError::too_many_requests(format!("too many fork pull request builds {what} this hour"))
        .retry_after(u64::try_from(seconds).unwrap_or(3600))
}

/// The latest settings file the pull request's base branch sent, which a fork build uses in place of its own.
async fn base_config(project_id: i64, base: &str) -> laravel::Result<Option<serde_json::Value>> {
    let base = base.to_string();
    Ok(db::query!(
        "SELECT config FROM builds WHERE project_id = {project_id} AND branch = {base} AND config IS NOT NULL \
           AND NOT from_fork ORDER BY id DESC LIMIT 1"
    )
    .scalar()
    .await?
    .flatten())
}

/// `POST /api/v1/builds/fork`.
pub async fn create(
    app: laravel::config::Section<crate::config::GithubApp>,
    limits: laravel::config::Section<fork_uploads::Limits>,
    request: axum::extract::Request,
) -> Response {
    respond(
        async {
            if !crate::forge::github_app::configured(&app) {
                return Err(ApiError::not_found());
            }
            let ip = laravel::http::Request::from_http(request);
            let (address, request) = (ip.ip(), ip.into_http());
            let bytes = axum::body::to_bytes(request.into_body(), 1024 * 1024)
                .await
                .map_err(|_| ApiError::bad_request("the request body is at most 1 MB"))?;
            let ForkCreate { fork: claim, build: params } =
                serde_json::from_slice(&bytes).map_err(|e| ApiError::unreadable(&e))?;
            // Before GitHub is asked: each check costs the project's installation three calls
            let repository = claim.repository.to_lowercase();
            if !within(&format!("address:{address}"), limits.per_address).await? {
                return Err(too_many("from this address"));
            }
            if !within(&format!("checks:{repository}"), limits.checks_per_repository).await? {
                return Err(too_many("for this repository"));
            }
            let verified = match fork_uploads::verify(&app, &claim).await? {
                Ok(verified) => verified,
                Err(refused) => return Err(ApiError::forbidden(refused.0)),
            };
            let pull_request = format!("{repository}#{}", claim.pr_number);
            if !within(&format!("pr:{pull_request}"), limits.per_pull_request).await? {
                return Err(too_many("for this pull request"));
            }
            let project = verified.project;
            // Its own nonces, so a fork run never gets a build someone's token made
            let nonce = format!("fork:{pull_request}:{}:{}", claim.commit, params.nonce.as_deref().unwrap_or("-"));
            if nonce.len() > 200 {
                return Err(ApiError::bad_request("nonce is too long"));
            }
            let existing: Option<bool> = {
                let (id, nonce) = (project.id, nonce.clone());
                db::query!("SELECT from_fork FROM builds WHERE project_id = {id} AND nonce = {nonce}").scalar().await?
            };
            if existing == Some(false) {
                return Err(ApiError::conflict("that build wasn't made from a fork pull request"));
            }
            let params = CreateParams {
                commit: claim.commit.to_lowercase(),
                branch: verified.branch,
                source: None,
                pr_number: Some(claim.pr_number),
                base_branch: Some(verified.base_branch.clone()),
                mode: "ci".into(),
                nonce: Some(nonce),
                config: base_config(project.id, &verified.base_branch).await?,
                ..params
            };
            crate::domain::processing::expire_abandoned(Some(project.id)).await?;
            let build = domain::create(&project, &params, None).await.map_err(ApiError::from)?;
            let id = build.id;
            let warning = serde_json::json!([SETTINGS_WARNING]);
            db::query!(
                "UPDATE builds SET from_fork = true, \
                   warnings = CASE WHEN COALESCE(warnings, '[]') @> {warning} THEN warnings \
                   ELSE COALESCE(warnings, '[]') || {warning} END \
                 WHERE id = {id}"
            )
            .update()
            .await?;
            let build = Build::find(id).await?.ok_or_else(ApiError::not_found)?;
            crate::live::tell(project.id, Some(build.id)).await;
            let organization = Organization::find(project.organization_id).await?.ok_or_else(ApiError::not_found)?;
            let response = BuildResponse::new(&build, &project, &organization)
                .with_blocked(&build, &project, &organization)
                .await?;
            tracing::info!(project = project.id, build = id, %pull_request, run = claim.run_id, "fork pull request build");
            Ok(ForkBuildResponse { build: response, upload_token: fork_uploads::upload_token(id)? })
        }
        .await,
    )
}
