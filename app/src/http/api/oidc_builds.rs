//! `POST /api/v1/builds/oidc`: a build from a GitHub Actions run with no VisualCI token, by its OIDC ID token
//! (`forge::github_oidc`, sc-12401). The ID token is the bearer token; the body is the build, as `POST /api/v1/builds`
//! takes it, and optionally the project (`org/project`) when several are linked to the repository. A repository with
//! no project yet gets one on its first run (`forge::oidc_projects`). The answer is the build (made, or joined by the
//! run's other jobs with the same suite name) and a token for that build's uploads alone.

use axum::response::Response;
use laravel::db;
use serde::{Deserialize, Serialize};

use super::ApiError;
use super::builds::{BuildResponse, respond};
use crate::domain::builds::{self as domain, CreateParams};
use crate::forge::github_oidc::{self, Settings};
use crate::forge::oidc_projects::{self, Target};
use crate::forge::upload_tokens::{self, Kind};
use crate::models::Organization;

pub fn routes(route: &mut laravel::prelude::Router) {
    route.post("/v1/builds/oidc", create);
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OidcCreate {
    pub build: CreateParams,
    /// `org/project`, when more than one project is linked to the repository.
    #[serde(default)]
    pub project: Option<String>,
}

#[derive(Debug, Serialize)]
struct OidcBuildResponse {
    #[serde(flatten)]
    build: BuildResponse,
    /// The bearer token for this build's uploads, finalize and status, for [`upload_tokens::TOKEN_HOURS`] hours.
    upload_token: String,
}

fn too_many(message: String) -> ApiError {
    let seconds = 3600 - laravel::now().timestamp().as_second().rem_euclid(3600);
    ApiError::too_many_requests(message).retry_after(u64::try_from(seconds).unwrap_or(3600))
}

/// `POST /api/v1/builds/oidc`.
pub async fn create(
    app: laravel::config::Section<crate::config::GithubApp>,
    settings: laravel::config::Section<Settings>,
    request: axum::extract::Request,
) -> Response {
    respond(
        async {
            use laravel::time::ToSpan;
            if !crate::forge::github_app::configured(&app) {
                return Err(ApiError::not_found());
            }
            let (parts, body) = request.into_parts();
            let token = super::bearer(&parts)
                .filter(|t| !t.is_empty())
                .ok_or_else(|| {
                    ApiError::unauthorized(
                        "send the GitHub Actions ID token as the bearer token: the job needs `permissions: id-token: \
                         write`",
                    )
                })?
                .to_string();
            let bytes = axum::body::to_bytes(body, 1024 * 1024)
                .await
                .map_err(|_| ApiError::bad_request("the request body is at most 1 MB"))?;
            let OidcCreate { build: sent, project: named } =
                serde_json::from_slice(&bytes).map_err(|e| ApiError::unreadable(&e))?;
            // The body checked as the build will be made (a CI build, its nonce the server's), before the token is
            // counted or GitHub asked anything
            let as_made = CreateParams { mode: "ci".into(), source: None, nonce: None, ..sent.clone() };
            domain::check(&as_made).map_err(ApiError::bad_request)?;
            let claims = match github_oidc::verify(&settings, &token, &settings.audience).await? {
                Ok(claims) => claims,
                Err(refused) => return Err(ApiError::unauthorized(refused.0)),
            };
            // Counted once the token is GitHub's, before GitHub is asked anything about it
            let hour = laravel::now().timestamp().as_second().div_euclid(3600);
            let exchanges = laravel::cache::increment_or_add(
                &format!("oidc-builds:repository:{}:{hour}", claims.repository_id),
                1,
                2.hours(),
            )
            .await?;
            if exchanges > i64::from(settings.exchanges_per_repository) {
                return Err(too_many(format!("too many ID tokens exchanged for {} this hour", claims.repository)));
            }
            let target =
                match crate::domain::boxed(|| oidc_projects::project_for(&app, &claims, named.as_deref())).await? {
                    Ok(target) => target,
                    Err(refused) => return Err(ApiError::forbidden(refused.0)),
                };
            let installation = target.installation().to_string();
            let bound = match crate::domain::boxed(|| github_oidc::bind(&app, &installation, &claims, &sent)).await? {
                Ok(bound) => bound,
                Err(refused) => return Err(ApiError::forbidden(refused.0)),
            };
            // A first run's project, made only now the run is bound: never for a fork or an outsider's event
            let project = match target {
                Target::Linked(project) => *project,
                Target::FirstRun(first) => match crate::domain::boxed(|| oidc_projects::create(&first, &claims)).await?
                {
                    Ok(project) => project,
                    Err(refused) => return Err(ApiError::forbidden(refused.0)),
                },
            };
            // The action's own nonce, so every job of the run attempt with this suite name joins one build, made by
            // the server from the token's claims alone
            let nonce = format!("{}-{}-{}", claims.run_id, claims.run_attempt, sent.name);
            let existing: Option<i64> = {
                let (id, nonce) = (project.id, nonce.clone());
                db::query!("SELECT id FROM builds WHERE project_id = {id} AND nonce = {nonce}").scalar().await?
            };
            // A run attempt's new builds, one per suite name: a replayed ID token can't make more
            let suite_key =
                format!("oidc-suite:{}:{}.{}:{}", claims.repository_id, claims.run_id, claims.run_attempt, sent.name);
            if existing.is_none() && laravel::cache::add(&suite_key, 1, 1.days()).await? {
                let run_key = format!("oidc-run:{}:{}.{}", claims.repository_id, claims.run_id, claims.run_attempt);
                if laravel::cache::increment_or_add(&run_key, 1, 1.days()).await? > i64::from(settings.builds_per_run) {
                    laravel::cache::increment_or_add(&run_key, -1, 1.days()).await?;
                    laravel::cache::forget(&suite_key).await?;
                    return Err(ApiError::too_many_requests(format!(
                        "this run attempt has made {} builds, the most one may: use fewer suite names",
                        settings.builds_per_run
                    )));
                }
            }
            let mut environment_info = match sent.environment_info.clone() {
                Some(serde_json::Value::Object(map)) => map,
                _ => serde_json::Map::new(),
            };
            environment_info.insert("provider".into(), "github".into());
            environment_info.insert("auth".into(), "github_oidc".into());
            environment_info.insert(
                "job_url".into(),
                format!(
                    "https://github.com/{}/actions/runs/{}/attempts/{}",
                    claims.repository, claims.run_id, claims.run_attempt
                )
                .into(),
            );
            let params = CreateParams {
                commit: bound.commit.clone(),
                branch: bound.branch.clone(),
                source: None,
                pr_number: bound.pr_number,
                base_branch: bound.base_branch,
                mode: "ci".into(),
                nonce: Some(nonce),
                environment_info: Some(serde_json::Value::Object(environment_info)),
                ..sent
            };
            crate::domain::processing::expire_abandoned(Some(project.id)).await?;
            let build =
                crate::domain::boxed(|| domain::create(&project, &params, None)).await.map_err(ApiError::from)?;
            // A build the nonce found must be this run's: never a fork's, and on the run's commit and branch
            if build.from_fork || !build.commit_sha.eq_ignore_ascii_case(&bound.commit) || build.branch != bound.branch
            {
                return Err(ApiError::conflict(
                    "this run's build for that suite was made for another commit or branch",
                ));
            }
            crate::live::tell(project.id, Some(build.id)).await;
            let organization = Organization::find(project.organization_id).await?.ok_or_else(ApiError::not_found)?;
            let response = BuildResponse::new(&build, &project, &organization)
                .with_blocked(&build, &project, &organization)
                .await?;
            tracing::info!(
                project = project.id,
                build = build.id,
                repository = %claims.repository,
                run = %claims.run_id,
                event = %claims.event_name,
                "GitHub Actions OIDC build"
            );
            Ok(OidcBuildResponse { build: response, upload_token: upload_tokens::issue(Kind::GithubOidc, build.id)? })
        }
        .await,
    )
}
