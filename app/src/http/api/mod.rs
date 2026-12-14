//! The REST API, under `/api` (`/api/v1/...`): the CLI's and client libraries'. Answers and errors keep today's JSON
//! (the golden files in tests/golden): errors are `{"error": <kind>, "description": <message>}`, and an unreadable body
//! is a 422 `{"error": "invalid body: …"}`.

pub mod build_snapshots;
pub mod builds;
pub mod ci_job;
pub mod compare_slots;
pub mod downloads;
pub mod fork_builds;
pub mod oidc_builds;
pub mod organizations;
mod retries;
pub mod support;
pub mod versions;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use laravel::prelude::*;
use serde_json::json;

use crate::auth::{Principal, Role};
use crate::models::{Organization, Project};

pub fn routes(route: &mut Router) {
    route.get("/v1/version", async || {
        Json(json!({ "visualci": env!("CARGO_PKG_VERSION"), "laravel": laravel::VERSION }))
    });
    route.get("/v1/whoami", crate::auth::whoami);
    builds::routes(route);
    fork_builds::routes(route);
    oidc_builds::routes(route);
    retries::routes(route);
    route.post("/v1/support/feedback", support::feedback);
    organizations::routes(route);
    downloads::routes(route);
    versions::routes(route);
    crate::auth::device::api_routes(route);
    super::live::api_routes(route);
    route.fallback(async || laravel::abort(404));
}

/// An API error, in today's JSON.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    body: serde_json::Value,
}

impl ApiError {
    #[must_use]
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_REQUEST, body: json!({ "error": "Bad Request", "description": message.into() }) }
    }

    #[must_use]
    pub fn conflict(message: impl Into<String>) -> Self {
        Self { status: StatusCode::CONFLICT, body: json!({ "error": "conflict", "description": message.into() }) }
    }

    #[must_use]
    pub fn too_many_requests(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            body: json!({ "error": "too_many_requests", "description": message.into() }),
        }
    }

    /// Ask the client to wait `seconds` before trying again: `retry_after` in the body and a `Retry-After` header.
    #[must_use]
    pub fn retry_after(mut self, seconds: u64) -> Self {
        self.body["retry_after"] = json!(seconds);
        self
    }

    #[must_use]
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            body: json!({ "error": "unauthorized", "description": message.into() }),
        }
    }

    #[must_use]
    pub fn unprocessable(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            body: json!({ "error": "unprocessable", "description": message.into() }),
        }
    }

    #[must_use]
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self { status: StatusCode::FORBIDDEN, body: json!({ "error": "forbidden", "description": message.into() }) }
    }

    /// A handler's refusal (`laravel::abort_with`) with its status and message; a server error as one.
    #[must_use]
    pub fn refused(e: laravel::Error) -> Self {
        let status = e.status();
        let kind = match status {
            StatusCode::FORBIDDEN => "forbidden",
            StatusCode::NOT_FOUND => return Self::not_found(),
            StatusCode::CONFLICT => "conflict",
            StatusCode::UNPROCESSABLE_ENTITY => "unprocessable",
            s if s.is_client_error() => "Bad Request",
            _ => return Self::server(&e),
        };
        Self { status, body: json!({ "error": kind, "description": e.to_string() }) }
    }

    #[must_use]
    pub fn not_found() -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            body: json!({ "error": "not_found", "description": "Resource was not found" }),
        }
    }

    #[must_use]
    pub fn unreadable(e: &serde_json::Error) -> Self {
        Self { status: StatusCode::UNPROCESSABLE_ENTITY, body: json!({ "error": format!("invalid body: {e}") }) }
    }

    #[must_use]
    pub fn server(e: &laravel::Error) -> Self {
        if super::busy(e) {
            tracing::warn!("API request: every database connection is busy");
            return Self {
                status: StatusCode::SERVICE_UNAVAILABLE,
                body: json!({ "error": "busy", "description": "VisualCI is busy right now: retry in a few seconds." }),
            };
        }
        tracing::error!(error = %e, "API request failed");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            body: json!({ "error": "internal_server_error", "description": "Internal Server Error" }),
        }
    }
}

impl From<laravel::Error> for ApiError {
    fn from(e: laravel::Error) -> Self {
        Self::server(&e)
    }
}

impl From<Result<crate::domain::builds::Invalid, laravel::Error>> for ApiError {
    fn from(e: Result<crate::domain::builds::Invalid, laravel::Error>) -> Self {
        match e {
            Ok(crate::domain::builds::Invalid::Message(m)) => Self::bad_request(m),
            Ok(crate::domain::builds::Invalid::Conflict(m)) => Self::conflict(m),
            Err(e) => Self::server(&e),
        }
    }
}

impl axum::response::IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        let retry_after = self.body["retry_after"].as_u64();
        let mut response = axum::response::IntoResponse::into_response((self.status, axum::Json(self.body)));
        // A busy or unavailable answer says when to try again, as asked ([`ApiError::retry_after`]) or after the usual
        // RETRY_AFTER_SECONDS: the CLI waits that long between its tries.
        if matches!(self.status, StatusCode::SERVICE_UNAVAILABLE | StatusCode::TOO_MANY_REQUESTS) {
            let seconds = retry_after.unwrap_or_else(|| u64::from(super::RETRY_AFTER_SECONDS));
            response.headers_mut().insert(axum::http::header::RETRY_AFTER, seconds.into());
        }
        response
    }
}

/// A JSON body, read strictly: a field the endpoint doesn't take, a missing one or a wrong type is a 422 that says
/// which, never ignored. The request structs deny unknown fields.
pub struct Body<T>(pub T);

impl<T: serde::de::DeserializeOwned, S: Send + Sync> axum::extract::FromRequest<S> for Body<T> {
    type Rejection = axum::response::Response;

    async fn from_request(request: axum::extract::Request, state: &S) -> Result<Self, Self::Rejection> {
        use axum::response::IntoResponse as _;
        let bytes = axum::body::Bytes::from_request(request, state).await.map_err(|e| e.into_response())?;
        serde_json::from_slice(&bytes).map(Body).map_err(|e| ApiError::unreadable(&e).into_response())
    }
}

/// The header that names the project (`org/project`) when the token is a person's rather than a project's.
pub const PROJECT_HEADER: &str = "x-visualci-project";

/// The project a CI request is for: a project token's own, or for a personal token the project the
/// `X-VisualCI-Project` header names, when its person may send builds there (member or admin).
pub struct ApiProject {
    pub project: Project,
    pub organization: Organization,
    pub principal: Principal,
    /// With a build's upload token ([`ApiUpload`] only), the one build it may touch.
    pub upload_build: Option<i64>,
}

/// The request's bearer token, if it has one.
#[must_use]
pub fn bearer(parts: &Parts) -> Option<&str> {
    parts
        .headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
}

/// [`ApiProject`], or a build's upload token (`forge::upload_tokens`): a fork pull request's run's, or a GitHub Actions
/// run's from its OIDC ID token. Only the routes of a build in the CI API take one, and only for its own build
/// ([`builds::own_build`]). Everything else refuses it.
pub struct ApiUpload(pub ApiProject);

impl<S: Send + Sync> FromRequestParts<S> for ApiUpload {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        use crate::forge::upload_tokens::{self, Kind};
        let bearer = bearer(parts).and_then(|t| Kind::of(t).map(|kind| (kind, t)));
        let Some((kind, token)) = bearer else { return ApiProject::from_request_parts(parts, state).await.map(Self) };
        let expired = || ApiError::unauthorized("the build's upload token has expired or is invalid");
        let build_id = upload_tokens::build_of(kind, token).ok_or_else(expired)?;
        // Each kind's token is for a build of its own kind: a fork's build, or one that isn't from a fork
        let build = crate::models::Build::find(build_id)
            .await?
            .filter(|b| b.from_fork == (kind == Kind::Fork))
            .ok_or_else(expired)?;
        upload_tokens::may_use(&build, &parts.method).map_err(ApiError::forbidden)?;
        let project = Project::find_live(build.project_id).await?.ok_or_else(ApiError::not_found)?;
        let organization = Organization::find(project.organization_id).await?.ok_or_else(ApiError::not_found)?;
        let token_name = match kind {
            Kind::Fork => "a fork pull request's run",
            Kind::GithubOidc => "a GitHub Actions run (OIDC)",
        };
        let principal = Principal::Project { project_id: project.id, token_id: 0, token_name: token_name.into() };
        Ok(Self(ApiProject { project, organization, principal, upload_build: Some(build_id) }))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for ApiProject {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let token = bearer(parts).unwrap_or_default().to_string();
        let principal = Principal::from_request_parts(parts, state).await.map_err(|_| {
            ApiError::unauthorized(if token.is_empty() {
                "missing project token"
            } else if token.starts_with("vcu_") {
                "invalid personal access token"
            } else {
                "invalid project token"
            })
        })?;
        let project = match &principal {
            Principal::Project { project_id, .. } => {
                Project::find_live(*project_id).await?.ok_or_else(ApiError::not_found)?
            }
            Principal::User { .. } => {
                let named = parts.headers.get(PROJECT_HEADER).and_then(|v| v.to_str().ok()).ok_or_else(|| {
                    ApiError::bad_request(
                        "a personal access token needs the project: set `project: org/project` in visualci.yml or \
                         pass --project",
                    )
                })?;
                let (org, slug) =
                    named.split_once('/').ok_or_else(|| ApiError::bad_request("the project is org/project"))?;
                let project = project_by_slugs(org, slug).await?.ok_or_else(ApiError::not_found)?;
                match principal.role_in(&project).await? {
                    Some(role) if role >= Role::Member => project,
                    Some(_) => return Err(ApiError::unauthorized("read-only members can't send builds")),
                    None => return Err(ApiError::not_found()),
                }
            }
        };
        let organization = Organization::find(project.organization_id).await?.ok_or_else(ApiError::not_found)?;
        Ok(Self { project, organization, principal, upload_build: None })
    }
}

/// A project by its organization's slug and its own.
///
/// # Errors
/// On a database error.
pub async fn project_by_slugs(org: &str, slug: &str) -> laravel::Result<Option<Project>> {
    let Some(organization) = Organization::by_slug(org).await? else {
        return Ok(None);
    };
    Project::live().filter(Project::organization_id.eq(organization.id) & Project::slug.eq(slug)).first().await
}

#[cfg(test)]
mod retry_after_tests {
    use super::*;

    /// A busy answer says when to try again: the CLI waits as Retry-After asks, so a run rides out a full server.
    #[test]
    fn busy_answers_say_when_to_try_again() {
        let header = |e: ApiError| {
            axum::response::IntoResponse::into_response(e)
                .headers()
                .get(axum::http::header::RETRY_AFTER)
                .map(|v| v.to_str().unwrap_or_default().to_string())
        };
        assert_eq!(header(ApiError::too_many_requests("busy").retry_after(10)).as_deref(), Some("10"));
        let default = super::super::RETRY_AFTER_SECONDS.to_string();
        assert_eq!(header(ApiError::too_many_requests("busy")), Some(default), "the usual wait unless asked");
        assert_eq!(header(ApiError::bad_request("no")), None, "only busy and unavailable answers");
    }
}
