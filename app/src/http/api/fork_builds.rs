//! `POST /api/v1/builds/fork`: a build from a fork pull request's GitHub Actions run, which has no token
//! (`forge::fork_uploads`, sc-12111). Sent twice: the first answer is a challenge, and once the run has uploaded the
//! artifact it names, the same request with `proof` gets a pull request build of the pull request's head, with the
//! base branch's settings, and a token for that build's uploads alone.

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

/// The first answer: the challenge, and the artifact the run uploads to prove the claim is its own.
#[derive(Debug, Serialize)]
struct Prove {
    challenge: String,
    artifact: String,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum Answer {
    Prove { prove: Prove },
    Made(Box<ForkBuildResponse>),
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
    add_n(key, 1).await
}

/// Add `n` (which may be negative) to `key`'s count this hour, atomically, and give the count.
async fn add_n(key: &str, n: i64) -> Result<i64, ApiError> {
    use laravel::time::ToSpan;
    let hour = laravel::now().timestamp().as_second().div_euclid(3600);
    Ok(laravel::cache::increment_or_add(&format!("fork-builds:{key}:{hour}"), n, 2.hours()).await?)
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

/// How often a proof may be tried with one challenge: the CLI tries 12 times while GitHub lists the artifact.
const PROOF_TRIES: i64 = 20;

/// Fork builds one organization's projects made in the last 30 days: all of them, one fork's and one author's (by
/// GitHub's ids, which renames keep).
struct Made {
    all: i64,
    this_fork: i64,
    this_author: i64,
}

async fn org_builds_this_month(organization_id: i64, head: &str, author: &str) -> laravel::Result<Made> {
    let row = db::query!(
        "SELECT COUNT(*)::BIGINT AS all_builds, \
           (COUNT(*) FILTER (WHERE b.environment_info->>'head_repository_id' = {head}))::BIGINT AS this_fork, \
           (COUNT(*) FILTER (WHERE b.environment_info->>'pull_request_author_id' = {author}))::BIGINT AS this_author \
         FROM builds b JOIN projects p ON p.id = b.project_id \
         WHERE p.organization_id = {organization_id} AND b.from_fork AND b.created_at > now() - interval '30 days'"
    )
    .select()
    .await?
    .into_iter()
    .next();
    Ok(match row {
        Some(r) => Made {
            all: r.try_get("all_builds")?,
            this_fork: r.try_get("this_fork")?,
            this_author: r.try_get("this_author")?,
        },
        None => Made { all: 0, this_fork: 0, this_author: 0 },
    })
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
            // Before GitHub is asked (three calls on the project's installation, then the artifact list): each
            // address's requests, and the claims it refused from the address. A check reserves its place in the
            // refusals first, so requests sent at once can't pass the gate together, and gives it back unless GitHub
            // refuses the claim.
            let repository = claim.repository.to_lowercase();
            if !within(&format!("address:{address}"), limits.per_address).await? {
                return Err(too_many("from this address"));
            }
            let refusals = format!("refused:{address}");
            if add_n(&refusals, 1).await? > i64::from(limits.refusals_per_address) {
                add_n(&refusals, -1).await?;
                return Err(too_many("refused from this address"));
            }
            let prepared = match fork_uploads::prepare(&claim).await {
                Ok(Ok(prepared)) => prepared,
                Ok(Err(refused)) => return Err(ApiError::forbidden(refused.0)),
                Err(e) => {
                    add_n(&refusals, -1).await?;
                    return Err(e.into());
                }
            };
            let gate = match claim.proof.as_deref() {
                // A first claim: GitHub is asked for each repository and installation only so often, once a run (its
                // suites and retries share it), and one address takes at most a tenth of either
                None => {
                    use laravel::time::ToSpan;
                    let run = format!("fork-first:{repository}:{}", claim.run_id);
                    let installation = format!("installation:{}", prepared.installation);
                    let share = |limit: u32| limit.div_ceil(10);
                    let limited = if !laravel::cache::add(&run, 1, 1.hours()).await? {
                        Ok(())
                    } else if !within(&format!("checks:{repository}:{address}"), share(limits.checks_per_repository))
                        .await?
                        || !within(&format!("{installation}:{address}"), share(limits.checks_per_installation)).await?
                    {
                        Err(too_many("checked from this address"))
                    } else if !within(&format!("checks:{repository}"), limits.checks_per_repository).await? {
                        Err(too_many("checked for this repository"))
                    } else if !within(&installation, limits.checks_per_installation).await? {
                        Err(too_many("checked for this repository's GitHub App installation"))
                    } else {
                        Ok(())
                    };
                    // A refused claim leaves the run uncounted, so its next claim is counted
                    if limited.is_err() {
                        laravel::cache::forget(&run).await?;
                    }
                    limited
                }
                // A proof: only for a challenge VisualCI gave, and only so many tries each
                Some(challenge) => {
                    let artifact = fork_uploads::proof_artifact(challenge);
                    if laravel::cache::get::<String>(&format!("fork-challenge:{artifact}")).await?.is_none() {
                        Err(ApiError::forbidden("that challenge wasn't given for this run's build, or it has expired"))
                    } else if add(&format!("proof:{artifact}")).await? > PROOF_TRIES {
                        Err(ApiError::too_many_requests("this challenge was tried too often: ask for a new one"))
                    } else {
                        Ok(())
                    }
                }
            };
            if let Err(e) = gate {
                add_n(&refusals, -1).await?;
                return Err(e);
            }
            let verified = match crate::domain::boxed(|| fork_uploads::confirm(&app, &claim, prepared)).await {
                Ok(Ok(verified)) => verified,
                Ok(Err(refused)) => return Err(ApiError::forbidden(refused.0)),
                Err(e) => {
                    add_n(&refusals, -1).await?;
                    return Err(e.into());
                }
            };
            add_n(&refusals, -1).await?;
            let project = verified.project;
            if !base_has_suite(project.id, &verified.base_branch, &sent.name).await? {
                return Err(ApiError::unprocessable(format!(
                    "{} has no suite named {:?}: a fork pull request's build uses the base branch's suites",
                    verified.base_branch, sent.name
                )));
            }
            // One build per run attempt and suite, named by the server alone
            let pull_request = format!("{repository}#{}", claim.pr_number);
            let nonce = format!(
                "fork:{pull_request}:{}:{}.{}:{}",
                claim.commit.to_lowercase(),
                claim.run_id,
                verified.run_attempt,
                sent.name
            );
            if nonce.len() > 200 {
                return Err(ApiError::bad_request("the suite name is too long"));
            }
            let taken = || {
                ApiError::conflict(
                    "this run attempt's build for that suite was already made: re-run the job, or push a new commit",
                )
            };
            let existing: Option<i64> = {
                let (id, nonce) = (project.id, nonce.clone());
                db::query!("SELECT id FROM builds WHERE project_id = {id} AND nonce = {nonce}").scalar().await?
            };
            if existing.is_some() {
                return Err(taken());
            }
            // The first request: a challenge, which the run proves is its own by uploading the artifact it names
            let Some(challenge) = claim.proof.as_deref() else {
                let challenge = fork_uploads::challenge();
                let artifact = fork_uploads::proof_artifact(&challenge);
                use laravel::time::ToSpan;
                laravel::cache::put(&format!("fork-challenge:{artifact}"), &nonce, 2.hours()).await?;
                return Ok(Answer::Prove { prove: Prove { challenge, artifact } });
            };
            let artifact = fork_uploads::proof_artifact(challenge);
            let issued: Option<String> = laravel::cache::get(&format!("fork-challenge:{artifact}")).await?;
            if issued.as_deref() != Some(nonce.as_str()) {
                return Err(ApiError::forbidden("that challenge wasn't given for this run's build, or it has expired"));
            }
            if !verified.proven {
                return Err(ApiError::conflict(format!(
                    "GitHub doesn't list the artifact {artifact} on run {} yet: upload it from the run, then try again",
                    claim.run_id
                )));
            }
            // Proven: the limits count builds about to be made, not challenges or refusals
            if !within(&format!("pr:{pull_request}"), limits.per_pull_request).await? {
                return Err(too_many("for this pull request"));
            }
            if builds_this_month(project.id, claim.pr_number).await? >= i64::from(limits.per_pull_request_month) {
                return Err(ApiError::too_many_requests(
                    "this pull request has had its fork builds for the month: send them from a workflow_run workflow",
                ));
            }
            // The organization's fork builds, and one fork's and one author's part of them, so a stranger's few pull
            // requests can't use them up for everyone else's
            let made =
                org_builds_this_month(project.organization_id, &verified.head_repository_id, &verified.author_id).await?;
            let whose = if made.all >= i64::from(limits.per_organization_month) {
                Some("this organization's projects have")
            } else if made.this_fork >= i64::from(limits.per_organization_month / 5) {
                Some("this fork has")
            } else if made.this_author >= i64::from(limits.per_author_month) {
                Some("this pull request's author has")
            } else {
                None
            };
            if let Some(whose) = whose {
                return Err(ApiError::too_many_requests(format!(
                    "{whose} had the fork builds it may have this month: send them from a workflow_run workflow"
                )));
            }
            // The first proven claim wins, atomically across web processes; any other is refused, the build untouched
            if !laravel::cache::add(&format!("fork-made:{nonce}"), 1, laravel::time::ToSpan::days(1)).await? {
                return Err(taken());
            }
            laravel::cache::forget(&format!("fork-challenge:{artifact}")).await?;
            let environment_info = serde_json::json!({
                "provider": "github", "repository_url": format!("https://github.com/{repository}"),
                "head_repository": verified.head_repository, "pull_request_author": verified.author,
                "head_repository_id": verified.head_repository_id, "pull_request_author_id": verified.author_id,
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
                ci_job: None,
            };
            crate::domain::processing::expire_abandoned(Some(project.id)).await?;
            let made = crate::domain::boxed(|| domain::create(&project, &params, None)).await;
            let build = match made {
                Ok(build) => build,
                Err(e) => {
                    laravel::cache::forget(&format!("fork-made:{}", params.nonce.as_deref().unwrap_or_default())).await?;
                    return Err(ApiError::from(e));
                }
            };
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
            Ok(Answer::Made(Box::new(ForkBuildResponse { build: response, upload_token: fork_uploads::upload_token(id)? })))
        }
        .await,
    )
}
