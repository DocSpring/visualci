//! Builds over the CI API: create, register snapshots (with upload URLs for new files), finalize, and show.

use axum::response::Response;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde::{Deserialize, Serialize};

use super::{ApiError, ApiProject, Body};
use crate::auth::{Principal, Via};
use crate::domain::build_settings::BuildSettings;
use crate::domain::builds::{self as domain, CreateParams, Stats};
use crate::domain::snapshots::SnapshotParams;
use crate::models::{Build, Organization, Project};
use crate::storage::BlobStore;

pub fn routes(route: &mut Router) {
    route.post("/v1/builds", create);
    route.get("/v1/builds/{pid}", show);
    route.post("/v1/builds/{pid}/snapshots", add_snapshots);
    route.post("/v1/builds/{pid}/finalize", finalize);
}

/// The renderer version documents are drawn with: part of the render cache key.
#[must_use]
pub fn renderer_version() -> String {
    std::env::var("VISUALCI_RENDERER_VERSION").unwrap_or_else(|_| "1".to_string())
}

/// The web app's address, for links (`APP_URL`).
#[must_use]
pub fn app_url() -> String {
    laravel::config().app.url.trim_end_matches('/').to_string()
}

/// A build as the CI API answers it.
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
    pub stats: Stats,
    pub error: Option<String>,
    pub url: String,
    /// Things to point out about the build's settings: a ci_mode visualci.yml can't loosen, ignore rules that
    /// matched nothing.
    pub warnings: Vec<String>,
    /// Whether it has finished comparing and can be reviewed.
    pub reviewable: bool,
    /// Set when the build can't be compared because its organization is out of credits.
    pub blocked: Option<serde_json::Value>,
}

impl BuildResponse {
    #[must_use]
    pub fn new(build: &Build, project: &Project, organization: &Organization) -> Self {
        let settings = BuildSettings::new(project, build);
        Self {
            id: build.pid,
            number: build.number,
            project: format!("{}/{}", organization.slug, project.slug),
            state: build.state.clone(),
            review_state: build.review_state.clone(),
            conclusion: build.conclusion.clone(),
            ci_mode: settings.ci_mode().to_string(),
            passed: domain::passed(build, settings.ci_mode()),
            stats: domain::stats(build),
            error: build.error.clone(),
            url: format!("{}/{}/{}/builds/{}", app_url(), organization.slug, project.slug, build.number),
            warnings: serde_json::from_value(build.warnings.clone()).unwrap_or_default(),
            reviewable: domain::reviewable(build),
            blocked: None,
        }
    }
}

fn respond<T: Serialize>(result: Result<T, ApiError>) -> Response {
    match result {
        Ok(body) => axum::response::IntoResponse::into_response(axum::Json(body)),
        Err(e) => axum::response::IntoResponse::into_response(e),
    }
}

/// The project's build with this id.
async fn own_build(project: &Project, pid: Uuid) -> Result<Build, ApiError> {
    Build::query()
        .filter(Build::pid.eq(pid) & Build::project_id.eq(project.id))
        .first()
        .await?
        .ok_or_else(ApiError::not_found)
}

/// `POST /api/v1/builds`.
pub async fn create(auth: Result<ApiProject, ApiError>, Body(params): Body<CreateParams>) -> Response {
    respond(
        async {
            let ApiProject { project, organization, principal } = auth?;
            // A person's token: the build is theirs (a local one waits for review in their lists only).
            let creator = match &principal {
                Principal::User { user, via: Via::Token { .. } } => Some(user.id),
                _ => None,
            };
            let build = domain::create(&project, &params, creator).await.map_err(ApiError::from)?;
            Ok(BuildResponse::new(&build, &project, &organization))
        }
        .await,
    )
}

/// `GET /api/v1/builds/{pid}`.
pub async fn show(auth: Result<ApiProject, ApiError>, Params(pid): Params<Uuid>) -> Response {
    respond(
        async {
            let ApiProject { project, organization, .. } = auth?;
            let build = own_build(&project, pid).await?;
            Ok(BuildResponse::new(&build, &project, &organization))
        }
        .await,
    )
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotsParams {
    snapshots: Vec<SnapshotParams>,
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

/// `POST /api/v1/builds/{pid}/snapshots`: register up to 1000 snapshots, with an upload URL for each new file.
pub async fn add_snapshots(
    auth: Result<ApiProject, ApiError>,
    Params(pid): Params<Uuid>,
    Body(params): Body<SnapshotsParams>,
) -> Response {
    respond(
        async {
            let ApiProject { project, .. } = auth?;
            if params.snapshots.len() > 1000 {
                return Err(ApiError::bad_request("send at most 1000 snapshots per request"));
            }
            let store = BlobStore::current().await?;
            let build = own_build(&project, pid).await?;
            if build.state != "receiving" {
                return Err(ApiError::bad_request(format!(
                    "build {} is {}, not receiving snapshots",
                    build.number, build.state
                )));
            }
            let settings = BuildSettings::new(&project, &build);
            let version = renderer_version();
            let mut snapshots = Vec::with_capacity(params.snapshots.len());
            // Every snapshot is checked before any is written.
            for p in &params.snapshots {
                p.validate().map_err(ApiError::bad_request)?;
            }
            for p in &params.snapshots {
                let registration = crate::domain::snapshots::register(&build, &settings, &version, p)
                    .await?
                    .map_err(ApiError::conflict)?;
                snapshots.push(SnapshotUpload {
                    name: registration.snapshot.name.clone(),
                    platform: registration.snapshot.platform.clone(),
                    upload_url: if registration.needs_upload { Some(store.upload_url(&p.sha256)?) } else { None },
                    content_type: p.content_type.clone(),
                });
            }
            Ok(SnapshotsResponse { snapshots })
        }
        .await,
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FinalizeParams {
    #[serde(default, deserialize_with = "crate::domain::lenient::optional")]
    shard: Option<i32>,
    /// The build may have no snapshots on purpose; otherwise one that was sent none fails.
    #[serde(default)]
    allow_empty: bool,
    /// Why it has none ("inputs unchanged"): implies allow_empty, and shows in the build's summary.
    #[serde(default)]
    empty_reason: Option<String>,
}

/// `POST /api/v1/builds/{pid}/finalize`: a shard (or the build) has sent everything. An empty body is allowed.
pub async fn finalize(
    auth: Result<ApiProject, ApiError>,
    Params(pid): Params<Uuid>,
    body: axum::body::Bytes,
) -> Response {
    respond(
        async {
            let ApiProject { project, organization, .. } = auth?;
            let build = own_build(&project, pid).await?;
            let params: FinalizeParams = if body.iter().all(u8::is_ascii_whitespace) {
                FinalizeParams::default()
            } else {
                serde_json::from_slice(&body).map_err(|e| ApiError::unreadable(&e))?
            };
            let build = match params.empty_reason.as_deref() {
                Some(reason) => domain::allow_empty_because(build, reason).await.map_err(ApiError::from)?,
                None => build,
            };
            let allow_empty = params.allow_empty || params.empty_reason.is_some();
            let build = domain::finalize_shard(build, params.shard, allow_empty).await.map_err(ApiError::from)?;
            Ok(BuildResponse::new(&build, &project, &organization))
        }
        .await,
    )
}
