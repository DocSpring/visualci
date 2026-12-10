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
    Ok(add(key).await? <= i64::from(limit))
}

/// Add one to `key`'s count this hour, and give the count.
async fn add(key: &str) -> Result<i64, ApiError> {
    use laravel::time::ToSpan;
    let hour = laravel::now().timestamp().as_second().div_euclid(3600);
    Ok(laravel::cache::increment_or_add(&format!("fork-builds:{key}:{hour}"), 1, 2.hours()).await?)
}

/// `key`'s count this hour, without adding to it.
async fn count(key: &str) -> Result<i64, ApiError> {
    let hour = laravel::now().timestamp().as_second().div_euclid(3600);
    Ok(laravel::cache::get::<i64>(&format!("fork-builds:{key}:{hour}")).await?.unwrap_or(0))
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

/// Whether the base branch has a suite of this name: a fork build can't start new suites (each its own check and
/// pull request comment rows). `default` always counts.
async fn base_has_suite(project_id: i64, base: &str, name: &str) -> laravel::Result<bool> {
    if name == "default" {
        return Ok(true);
    }
    let (base, name) = (base.to_string(), name.to_string());
    Ok(db::query!(
        "SELECT 1 FROM builds WHERE project_id = {project_id} AND branch = {base} AND name = {name} AND NOT from_fork \
         LIMIT 1"
    )
    .scalar::<i32>()
    .await?
    .is_some())
}

/// Fork builds made for one pull request in the last 30 days.
async fn builds_this_month(project_id: i64, pr: i32) -> laravel::Result<i64> {
    Ok(db::query!(
        "SELECT COUNT(*)::BIGINT FROM builds WHERE project_id = {project_id} AND pr_number = {pr} AND from_fork \
           AND created_at > now() - interval '30 days'"
    )
    .scalar()
    .await?
    .unwrap_or(0))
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
            let (address, request) = (fork_uploads::address_key(ip.ip()), ip.into_http());
            let bytes = axum::body::to_bytes(request.into_body(), 1024 * 1024)
                .await
                .map_err(|_| ApiError::bad_request("the request body is at most 1 MB"))?;
            let ForkCreate { fork: claim, build: sent } =
                serde_json::from_slice(&bytes).map_err(|e| ApiError::unreadable(&e))?;
            // Before GitHub is asked (three calls on the project's installation): each address's requests, and the
            // claims GitHub already refused from it
            let repository = claim.repository.to_lowercase();
            if !within(&format!("address:{address}"), limits.per_address).await? {
                return Err(too_many("from this address"));
            }
            if count(&format!("refused:{address}")).await? >= i64::from(limits.refusals_per_address) {
                return Err(too_many("refused from this address"));
            }
            let verified = match crate::domain::boxed(|| fork_uploads::verify(&app, &claim)).await? {
                Ok(verified) => verified,
                Err(refused) => {
                    add(&format!("refused:{address}")).await?;
                    return Err(ApiError::forbidden(refused.0));
                }
            };
            // Only claims GitHub confirmed count against the repository, so bogus ones can't block it
            if !within(&format!("checks:{repository}"), limits.checks_per_repository).await? {
                return Err(too_many("for this repository"));
            }
            let pull_request = format!("{repository}#{}", claim.pr_number);
            if !within(&format!("pr:{pull_request}"), limits.per_pull_request).await? {
                return Err(too_many("for this pull request"));
            }
            let project = verified.project;
            if builds_this_month(project.id, claim.pr_number).await? >= i64::from(limits.per_pull_request_month) {
                return Err(ApiError::too_many_requests(
                    "this pull request has had its fork builds for the month: send them from a workflow_run workflow",
                ));
            }
            if !base_has_suite(project.id, &verified.base_branch, &sent.name).await? {
                return Err(ApiError::unprocessable(format!(
                    "{} has no suite named {:?}: a fork pull request's build uses the base branch's suites",
                    verified.base_branch, sent.name
                )));
            }
            // One build per run and suite, named by the server alone. The values are public, so whoever claims it
            // second gets no token: the build fails instead, and a stranger's claim can only turn its check red.
            let nonce = format!("fork:{pull_request}:{}:{}:{}", claim.commit.to_lowercase(), claim.run_id, sent.name);
            if nonce.len() > 200 {
                return Err(ApiError::bad_request("the suite name is too long"));
            }
            let existing: Option<i64> = {
                let (id, nonce) = (project.id, nonce.clone());
                db::query!("SELECT id FROM builds WHERE project_id = {id} AND nonce = {nonce}").scalar().await?
            };
            if let Some(id) = existing {
                let state: Option<String> = db::query!("SELECT state FROM builds WHERE id = {id} AND from_fork").scalar().await?;
                if state.as_deref() == Some("receiving") {
                    let why = "two requests claimed this fork pull request run's build, and only one may: send its \
                               snapshots from one job, or run the workflow again";
                    crate::domain::boxed(|| crate::domain::processing::abort(id, Some(why))).await?;
                }
                return Err(ApiError::conflict(
                    "this run's build was already claimed, so it has failed: run the workflow again (one job per suite)",
                ));
            }
            let environment_info = serde_json::json!({
                "provider": "github", "repository_url": format!("https://github.com/{repository}"),
                "job_url": verified.run_url,
            });
            let params = CreateParams {
                commit: claim.commit.to_lowercase(),
                branch: verified.branch,
                source: None,
                pr_number: Some(claim.pr_number),
                base_branch: Some(verified.base_branch.clone()),
                // The baseline comes from the base branch, never from ancestors the fork names
                parent_commits: Vec::new(),
                mode: "ci".into(),
                name: sent.name,
                shard_total: 1,
                subset: false,
                nonce: Some(nonce),
                config: base_config(project.id, &verified.base_branch).await?,
                environment: Some("ci".into()),
                environment_info: Some(environment_info),
            };
            crate::domain::processing::expire_abandoned(Some(project.id)).await?;
            let build = crate::domain::boxed(|| domain::create(&project, &params, None)).await.map_err(ApiError::from)?;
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
