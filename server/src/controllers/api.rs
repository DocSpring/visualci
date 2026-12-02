//! The CI API (`/api/v1`), used by the CLI and the client libraries. Authenticated with a project token:
//! `Authorization: Bearer vci_...`.

use axum::http::request::Parts;
use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    blobstore::BlobStore,
    models::{builds, downloads, feedback, project_tokens, projects, snapshots, user_tokens},
    settings::Settings,
    workers::process_build::{ProcessBuildWorker, ProcessBuildWorkerArgs},
};

/// A JSON body, read strictly: a field the endpoint doesn't take, a missing one or a wrong type is a 422 that says
/// which (serde's message: "unknown field `comitt`, expected one of `commit`, `branch`, …"), never ignored and never
/// a bare "Bad Request". The request structs deny unknown fields.
pub struct Body<T>(pub T);

impl<T, S> axum::extract::FromRequest<S> for Body<T>
where
    T: serde::de::DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(request: axum::extract::Request, state: &S) -> std::result::Result<Self, Self::Rejection> {
        let bytes = axum::body::Bytes::from_request(request, state).await.map_err(IntoResponse::into_response)?;
        serde_json::from_slice(&bytes).map(Body).map_err(|e| unreadable(&e))
    }
}

fn unreadable(e: &serde_json::Error) -> Response {
    (axum::http::StatusCode::UNPROCESSABLE_ENTITY, Json(serde_json::json!({ "error": format!("invalid body: {e}") })))
        .into_response()
}

/// The header that names the project (`org/project`) when the token is a person's (`vcu_`, from `visualci login`)
/// rather than a project's.
pub const PROJECT_HEADER: &str = "x-visualci-project";

/// The project behind the request's token: a project token's own project, or, for a personal access token, the project
/// the `X-VisualCI-Project` header names, when its person may send builds there (member or admin).
pub struct ProjectAuth(pub projects::Model);

impl axum::extract::FromRequestParts<AppContext> for ProjectAuth {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, ctx: &AppContext) -> Result<Self> {
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(|| Error::Unauthorized("missing project token".into()))?
            .trim();
        if token.starts_with(user_tokens::PREFIX) {
            let (user, _) = user_tokens::Model::authenticate(&ctx.db, token)
                .await
                .map_err(|e| token_error(e, "invalid personal access token"))?;
            let named = parts.headers.get(PROJECT_HEADER).and_then(|v| v.to_str().ok()).ok_or_else(|| {
                Error::BadRequest(
                    "a personal access token needs the project: set `project: org/project` in visualci.yml or pass \
                     --project"
                        .into(),
                )
            })?;
            let (org, slug) =
                named.split_once('/').ok_or_else(|| Error::BadRequest("the project is org/project".into()))?;
            let project = projects::Model::find_by_slugs(&ctx.db, org, slug).await.map_err(|_| Error::NotFound)?;
            let org = crate::models::organizations::Model::find_by_id(&ctx.db, project.organization_id)
                .await
                .map_err(|_| Error::NotFound)?;
            return match org.role_of(&ctx.db, user.id).await? {
                Some(role) if role.can_review() => Ok(Self(project)),
                Some(_) => Err(Error::Unauthorized("read-only members can't send builds".into())),
                None => Err(Error::NotFound),
            };
        }
        let (project, _) = project_tokens::Model::authenticate(&ctx.db, token)
            .await
            .map_err(|e| token_error(e, "invalid project token"))?;
        Ok(Self(project))
    }
}

/// The request's bearer token, if any.
fn bearer(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
}

/// An unknown token is a 401; anything else (the database) is the server's fault, and saying "invalid token" would
/// send someone off to rotate a token that's fine.
fn token_error(e: loco_rs::model::ModelError, message: &str) -> Error {
    match e {
        loco_rs::model::ModelError::EntityNotFound => Error::Unauthorized(message.into()),
        other => {
            tracing::error!(error = %other, "token check failed");
            Error::Model(other)
        }
    }
}

#[derive(Debug, Serialize)]
pub struct BuildResponse {
    pub id: Uuid,
    pub number: i32,
    pub project: String,
    pub state: String,
    pub review_state: String,
    pub conclusion: Option<String>,
    pub ci_mode: String,
    /// Whether CI should pass, under the project's CI mode. `null` while running (or waiting for review in `wait`
    /// mode).
    pub passed: Option<bool>,
    pub stats: builds::Stats,
    pub error: Option<String>,
    pub url: String,
    /// Things to point out about the build's settings: a ci_mode visualci.yml can't loosen, ignore rules that
    /// matched nothing.
    pub warnings: Vec<String>,
    /// Whether it has finished comparing and can be reviewed.
    pub reviewable: bool,
    /// Set when the build can't be compared because its organization is out of credits: why, the credits used and
    /// the limit, when they renew, what fixes it, and a `message` to pass on to a person as it is
    /// (`organizations::Model::blocked`). Also on a build still receiving files, so CI hears before it finishes.
    pub blocked: Option<serde_json::Value>,
}

impl BuildResponse {
    pub fn new(build: &builds::Model, project: &projects::Model, org_slug: &str, settings: &Settings) -> Self {
        Self {
            id: build.pid,
            number: build.number,
            project: format!("{org_slug}/{}", project.slug),
            state: build.state.clone(),
            review_state: build.review_state.clone(),
            conclusion: build.conclusion.clone(),
            ci_mode: build.settings(project).ci_mode().to_string(),
            passed: build.passed(build.settings(project).ci_mode()),
            stats: build.stats(),
            error: build.error.clone(),
            url: format!("{}/{org_slug}/{}/builds/{}", settings.app_url(), project.slug, build.number),
            warnings: serde_json::from_value(build.warnings.clone()).unwrap_or_default(),
            reviewable: build.reviewable(),
            blocked: None,
        }
    }

    /// The response with `blocked` filled in: for a build stopped for credits, and for one still receiving files
    /// while its organization has none. A stopped build whose organization has credits again says so.
    ///
    /// # Errors
    /// On a database error.
    pub async fn with_blocked(
        mut self,
        db: &DatabaseConnection,
        build: &builds::Model,
        project: &projects::Model,
        settings: &Settings,
    ) -> Result<Self> {
        let stopped = build.error_code.as_deref() == Some(builds::OUT_OF_CREDITS);
        if !stopped && build.state != "receiving" {
            return Ok(self);
        }
        let org = crate::models::organizations::Model::find_by_id(db, project.organization_id).await?;
        let spender = Some(crate::models::organizations::Spender::of(project));
        self.blocked = match org.blocked(db, settings.app_url(), spender).await? {
            Some(b) => Some(b),
            None if stopped => Some(serde_json::json!({
                "reason": builds::OUT_OF_CREDITS,
                "resolved": true,
                "message": format!(
                    "{} has VisualCI credits again. Run CI again to compare this commit.",
                    org.name
                ),
            })),
            None => None,
        };
        Ok(self)
    }
}

async fn org_slug(ctx: &AppContext, project: &projects::Model) -> Result<String> {
    use crate::models::_entities::organizations;
    Ok(organizations::Entity::find_by_id(project.organization_id)
        .one(&ctx.db)
        .await?
        .map(|o| o.slug)
        .unwrap_or_default())
}

async fn own_build(ctx: &AppContext, project: &projects::Model, pid: Uuid) -> Result<builds::Model> {
    let build = builds::Model::find_by_pid(&ctx.db, pid).await.map_err(|_| Error::NotFound)?;
    if build.project_id != project.id {
        return Err(Error::NotFound);
    }
    Ok(build)
}

fn model_error(e: ModelError) -> Error {
    match e {
        // A snapshot name sent twice to one build with different content: a conflict, not a bad request.
        ModelError::Message(m) if m.contains(snapshots::ALREADY_UPLOADED) => {
            Error::CustomError(axum::http::StatusCode::CONFLICT, loco_rs::controller::ErrorDetail::new("conflict", m))
        }
        ModelError::Message(m) => Error::BadRequest(m),
        ModelError::EntityNotFound => Error::NotFound,
        other => Error::Model(other),
    }
}

#[debug_handler]
async fn create_build(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    headers: axum::http::HeaderMap,
    Body(params): Body<builds::CreateParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    // The project's earlier builds that stopped arriving are given up on now (also every few minutes by
    // `builds:expire`), so they don't sit "receiving" beside this one.
    crate::workers::expire_abandoned(&ctx, Some(project.id)).await?;
    let build = builds::Model::create(&ctx.db, &project, &params).await.map_err(model_error)?;
    // A person's token: the build is theirs (a local one waits for review in their lists only).
    if let Some(token) = bearer(&headers).filter(|t| t.starts_with(user_tokens::PREFIX))
        && let Ok((user, _)) = user_tokens::Model::authenticate(&ctx.db, token).await
    {
        builds::Model::set_creator(&ctx.db, build.id, user.id).await?;
    }
    let slug = org_slug(&ctx, &project).await?;
    format::json(
        BuildResponse::new(&build, &project, &slug, &settings)
            .with_blocked(&ctx.db, &build, &project, &settings)
            .await?,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotsParams {
    snapshots: Vec<snapshots::SnapshotParams>,
}

#[derive(Debug, Serialize)]
struct SnapshotUpload {
    name: String,
    platform: String,
    /// PUT the file here, with this content type. `null` when the server already has it.
    upload_url: Option<String>,
    content_type: String,
}

#[derive(Debug, Serialize)]
struct SnapshotsResponse {
    snapshots: Vec<SnapshotUpload>,
}

#[debug_handler]
/// Large suites (sc-8868): the run's manifest hash and one hash per group of names, before any files. The answer says
/// which groups the client must send; the rest are carried forward from their baselines when the build processes.
async fn check_groups(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    Body(params): Body<crate::models::build_groups::CheckParams>,
) -> Result<Response> {
    let build = own_build(&ctx, &project, pid).await?;
    let checked = crate::models::build_groups::check(&ctx.db, &build, &project, &params).await.map_err(model_error)?;
    format::json(checked)
}

async fn add_snapshots(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    Body(params): Body<SnapshotsParams>,
) -> Result<Response> {
    if params.snapshots.len() > 1000 {
        return bad_request("send at most 1000 snapshots per request");
    }
    let settings = Settings::from_context(&ctx)?;
    let store = BlobStore::from_context(&ctx)?;
    let build = own_build(&ctx, &project, pid).await?;
    let registrations = build
        .register_snapshots(&ctx.db, &project, &settings.renderer_version, &params.snapshots)
        .await
        .map_err(model_error)?;
    let snapshots = registrations
        .into_iter()
        .zip(&params.snapshots)
        .map(|(r, p)| SnapshotUpload {
            name: r.snapshot.name.clone(),
            platform: r.snapshot.platform.clone(),
            upload_url: r.needs_upload.then(|| store.upload_url(&p.sha256)),
            content_type: p.content_type.clone(),
        })
        .collect();
    format::json(SnapshotsResponse { snapshots })
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FinalizeParams {
    #[serde(default, deserialize_with = "crate::lenient::optional")]
    shard: Option<i32>,
    /// The build may have no snapshots on purpose; otherwise one that was sent none fails.
    #[serde(default)]
    allow_empty: bool,
    /// Why it has none ("inputs unchanged"): implies allow_empty, and shows in the build's summary.
    #[serde(default)]
    empty_reason: Option<String>,
}

#[debug_handler]
async fn finalize(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    body: axum::body::Bytes,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let build = own_build(&ctx, &project, pid).await?;
    let params: FinalizeParams = if body.iter().all(u8::is_ascii_whitespace) {
        FinalizeParams::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(p) => p,
            Err(e) => return Ok(unreadable(&e)),
        }
    };
    let shard = params.shard;
    let was_receiving = build.state == "receiving";
    let build = match params.empty_reason.as_deref() {
        Some(reason) => build.allow_empty_because(&ctx.db, reason).await.map_err(model_error)?,
        None => build,
    };
    let allow_empty = params.allow_empty || params.empty_reason.is_some();
    let build = build.finalize_shard(&ctx.db, shard, allow_empty).await.map_err(model_error)?;
    let build = if was_receiving { build.stop_if_out_of_credits(&ctx).await? } else { build };
    if was_receiving && build.state == "processing" {
        ProcessBuildWorker::perform_later(&ctx, ProcessBuildWorkerArgs { build_id: build.id }).await?;
    } else if was_receiving && build.state == "failed" {
        crate::workers::build_changed(&ctx, build.id).await?;
    }
    let slug = org_slug(&ctx, &project).await?;
    format::json(
        BuildResponse::new(&build, &project, &slug, &settings)
            .with_blocked(&ctx.db, &build, &project, &settings)
            .await?,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareParams {
    /// The snapshots to compare now, by name (and platform).
    snapshots: Vec<CompareTarget>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareTarget {
    name: String,
    #[serde(default)]
    platform: String,
}

/// Compare some snapshots of a build that's still receiving, for a local run that checks each test as it goes.
/// Each comes back with its state: `pending` while its file is missing or its PDF is rendering (ask again),
/// `unchanged`, `changed`, `added`, `ignored` or `failed`.
async fn compare(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    Body(params): Body<CompareParams>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let store = crate::blobstore::BlobStore::from_context(&ctx)?;
    let build = own_build(&ctx, &project, pid).await?;
    if params.snapshots.len() > 200 {
        return Err(Error::BadRequest("at most 200 snapshots per request".into()));
    }
    let wanted: Vec<(String, String)> = params.snapshots.into_iter().map(|t| (t.name, t.platform)).collect();
    let lock = builds::Model::lock(&ctx.db, build.id).await?;
    let build = builds::Model::find_by_id(&ctx.db, build.id).await?;
    let compared = build.compare_now(&ctx.db, &store, &settings.renderer_version, &wanted).await;
    lock.commit().await?;
    let compared = compared.map_err(|e| match e {
        Error::Message(m) => Error::BadRequest(m),
        other => other,
    })?;
    let missing: Vec<&str> = wanted
        .iter()
        .filter(|(n, p)| !compared.iter().any(|s| &s.name == n && &s.platform == p))
        .map(|(n, _)| n.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(Error::BadRequest(format!("not in build {}: {}", build.number, missing.join(", "))));
    }
    let slug = org_slug(&ctx, &project).await?;
    let build_url = format!("{}/{slug}/{}/builds/{}", settings.app_url(), project.slug, build.number);
    let list: Vec<serde_json::Value> = compared
        .iter()
        .map(|s| {
            serde_json::json!({
                "name": s.name, "platform": s.platform, "state": s.state, "environment": s.environment,
                "matched_environment": s.matched_environment, "error": s.error,
                "url": format!("{build_url}/snapshots/{}", s.pid),
            })
        })
        .collect();
    format::json(serde_json::json!({ "snapshots": list }))
}

#[debug_handler]
async fn show_build(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let build = own_build(&ctx, &project, pid).await?;
    let slug = org_slug(&ctx, &project).await?;
    format::json(
        BuildResponse::new(&build, &project, &slug, &settings)
            .with_blocked(&ctx.db, &build, &project, &settings)
            .await?,
    )
}

/// A bulk download of a build's images (sc-8869): `POST /api/v1/builds/{id or number}/downloads` with a filter
/// (`state`, `sides`, `glob`) returns the download, building or ready; `GET /api/v1/downloads/{id}` polls it. A ready
/// one has a `url` (an hour) to the tar.zst. Free.
async fn request_download(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    Path(build): Path<String>,
    Body(filter): Body<downloads::Filter>,
) -> Result<Response> {
    let build = match build.parse::<Uuid>() {
        Ok(pid) => own_build(&ctx, &project, pid).await?,
        Err(_) => {
            let number = build.trim_start_matches('#').parse().map_err(|_| Error::NotFound)?;
            builds::Model::find_by_number(&ctx.db, project.id, number).await.map_err(|_| Error::NotFound)?
        }
    };
    let (mut download, new) = downloads::Model::request(&ctx.db, &build, &filter).await.map_err(model_error)?;
    if new {
        crate::workers::build_download::BuildDownloadWorker::perform_later(
            &ctx,
            crate::workers::build_download::BuildDownloadWorkerArgs { download_id: download.id },
        )
        .await?;
        // A worker that runs inline (or quickly) has already finished it
        download = downloads::Model::find_by_pid(&ctx.db, download.pid).await.map_err(model_error)?;
    }
    format::json(download.to_json(&BlobStore::from_context(&ctx)?))
}

async fn show_download(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
) -> Result<Response> {
    let download = downloads::Model::find_by_pid(&ctx.db, pid).await.map_err(|_| Error::NotFound)?;
    let build = builds::Model::find_by_id(&ctx.db, download.build_id).await.map_err(|_| Error::NotFound)?;
    if build.project_id != project.id {
        return Err(Error::NotFound);
    }
    format::json(download.to_json(&BlobStore::from_context(&ctx)?))
}

#[derive(Debug, Serialize)]
struct SnapshotSummary {
    id: Uuid,
    name: String,
    platform: String,
    kind: String,
    state: String,
    review: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SnapshotFilter {
    state: Option<String>,
}

#[debug_handler]
async fn list_snapshots(
    ProjectAuth(project): ProjectAuth,
    State(ctx): State<AppContext>,
    Path(pid): Path<Uuid>,
    Query(filter): Query<SnapshotFilter>,
) -> Result<Response> {
    let build = own_build(&ctx, &project, pid).await?;
    let list: Vec<SnapshotSummary> = snapshots::Model::for_build(&ctx.db, build.id)
        .await?
        .into_iter()
        .filter(|s| filter.state.as_deref().is_none_or(|st| st == s.state || (st == "changes" && s.is_change())))
        .map(|s| SnapshotSummary {
            id: s.pid,
            name: s.name,
            platform: s.platform,
            kind: s.kind,
            state: s.state,
            review: s.review,
            error: s.error,
        })
        .collect();
    format::json(serde_json::json!({ "snapshots": list }))
}

/// Feedback about VisualCI itself (Standard Support level 1, standardsupport.dev): one-way, nobody replies. Takes a
/// personal access token or a project token.
#[debug_handler]
async fn support_feedback(
    State(ctx): State<AppContext>,
    headers: axum::http::HeaderMap,
    Json(report): Json<feedback::Report>,
) -> Result<Response> {
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or_default();
    let (user_id, project_id, account) = if token.starts_with(user_tokens::PREFIX) {
        let (user, _) =
            user_tokens::Model::authenticate(&ctx.db, token).await.map_err(|e| token_error(e, "invalid token"))?;
        (Some(user.id), None, format!("user:{}", user.id))
    } else {
        let (project, _) = project_tokens::Model::authenticate(&ctx.db, token)
            .await
            .map_err(|e| token_error(e, "a personal access token or a project token is required"))?;
        (None, Some(project.id), format!("project:{}", project.id))
    };
    let client = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(200).collect());
    let sender = feedback::Sender { user_id, project_id, account, channel: "api", client };
    match feedback::record(&ctx.db, sender, report).await {
        Ok((row, duplicate)) => {
            if !duplicate {
                crate::workers::notify_feedback::notify_later(&ctx, row.id).await?;
            }
            format::json(feedback::result(&row, duplicate))
        }
        Err(feedback::FeedbackError::Invalid(m)) => bad_request(m),
        Err(feedback::FeedbackError::RateLimited(m)) => {
            Ok((axum::http::StatusCode::TOO_MANY_REQUESTS, Json(serde_json::json!({ "error": m }))).into_response())
        }
        Err(feedback::FeedbackError::Model(e)) => Err(Error::Model(e)),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceCodeParams {
    /// What's asking, shown when the person approves: "visualci CLI on ada-laptop".
    #[serde(default)]
    name: String,
}

/// `visualci login`, step one: a code pair. The person opens `verification_uri_complete` (or `verification_uri` and
/// types `user_code`) and approves; the CLI polls `/device/token` with `device_code` every `interval` seconds.
#[debug_handler]
async fn device_code(State(ctx): State<AppContext>, Body(p): Body<DeviceCodeParams>) -> Result<Response> {
    let settings = Settings::from_context(&ctx)?;
    let (device_code, user_code) =
        crate::models::device_logins::start(&ctx.db, &p.name).await.map_err(|e| Error::BadRequest(e.to_string()))?;
    let uri = format!("{}/device", settings.app_url());
    format::json(serde_json::json!({
        "device_code": device_code,
        "user_code": user_code,
        "verification_uri": uri,
        "verification_uri_complete": format!("{uri}?code={user_code}"),
        "expires_in": crate::models::device_logins::LIFETIME_SECONDS,
        "interval": crate::models::device_logins::INTERVAL_SECONDS,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceTokenParams {
    device_code: String,
}

/// `visualci login`, step two, polled: `status` is `pending` (ask again), `denied`, `expired`, or `approved` with a new
/// personal access token (`token`), given once.
#[debug_handler]
async fn device_token(State(ctx): State<AppContext>, Body(p): Body<DeviceTokenParams>) -> Result<Response> {
    use crate::models::device_logins::{Poll, poll};
    let body = match poll(&ctx.db, &p.device_code).await? {
        Poll::Pending => serde_json::json!({ "status": "pending" }),
        Poll::Denied => serde_json::json!({ "status": "denied" }),
        Poll::Expired => serde_json::json!({ "status": "expired" }),
        Poll::Token { token, user_name } => {
            // The sign-in's security email (queued by `poll`).
            crate::notify::deliver_soon(&ctx);
            serde_json::json!({ "status": "approved", "token": token, "user": user_name })
        }
    };
    format::json(body)
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/v1")
        .add("/support/feedback", post(support_feedback))
        .add("/device/code", post(device_code))
        .add("/device/token", post(device_token))
        .add("/builds", post(create_build))
        .add("/builds/{pid}", get(show_build))
        .add("/builds/{pid}/groups", post(check_groups))
        .add("/builds/{pid}/snapshots", post(add_snapshots))
        .add("/builds/{pid}/snapshots", get(list_snapshots))
        .add("/builds/{pid}/finalize", post(finalize))
        .add("/builds/{pid}/compare", post(compare))
        .add("/builds/{pid}/downloads", post(request_download))
        .add("/downloads/{pid}", get(show_download))
}
