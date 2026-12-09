//! `GET` and `PATCH /api/v1/organizations/{org}`: an organization as MCP's `get_organization` answers it, and its name
//! and slug changed by an admin with the settings page's rules ([`crate::auth::orgs::change`]). `{org}` may be a slug
//! the organization had before a rename.

use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::Value;

use super::ApiError;
use crate::auth::{Principal, Role};
use crate::mcp::VisualCi;
use crate::models::{Organization, Project};

pub fn routes(route: &mut laravel::prelude::Router) {
    route.get("/v1/organizations/{org}", show);
    route.patch("/v1/organizations/{org}", update);
}

/// The fields `PATCH` takes; any other is refused (422, as [`super::Body`] does).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    project_threshold: Option<f64>,
    #[serde(default)]
    project_default_diff_options: Option<bool>,
    #[serde(default)]
    project_comment_when_unchanged: Option<bool>,
    #[serde(default)]
    billing_email: Option<String>,
}

fn unauthorized() -> ApiError {
    ApiError::unauthorized("a personal access token or a project token is required")
}

/// The organization and the caller's role there (`project` for a project token of one of its projects); a 404 for
/// anyone who can't see it.
async fn find(principal: &Principal, slug: &str) -> Result<(Organization, String), ApiError> {
    match principal {
        Principal::User { user, .. } => {
            let (id, _, role) = crate::auth::invitations::org_role(user, slug).await.map_err(ApiError::refused)?;
            Ok((Organization::find_or_fail(id).await?, role.as_str().to_string()))
        }
        Principal::Project { project_id, .. } => {
            let org = Organization::by_slug(slug).await?.ok_or_else(ApiError::not_found)?;
            let project = Project::find_live(*project_id).await?.ok_or_else(ApiError::not_found)?;
            if project.organization_id != org.id {
                return Err(ApiError::not_found());
            }
            Ok((org, "project".to_string()))
        }
    }
}

async fn answer(org: &Organization, role: &str, principal: &Principal) -> Result<axum::Json<Value>, ApiError> {
    VisualCi::organization_json(org, role, principal)
        .await
        .map(axum::Json)
        .map_err(|e| ApiError::server(&laravel::Error::msg(e.message.to_string())))
}

/// `GET /api/v1/organizations/{org}`: the organization, as MCP's `get_organization` answers it.
pub async fn show(
    principal: Result<Principal, laravel::Error>,
    laravel::prelude::Params(slug): laravel::prelude::Params<String>,
) -> Response {
    respond(show_org(principal, &slug).await)
}

async fn show_org(principal: Result<Principal, laravel::Error>, slug: &str) -> Result<axum::Json<Value>, ApiError> {
    let principal = principal.map_err(|_| unauthorized())?;
    let (org, role) = find(&principal, slug).await?;
    answer(&org, &role, &principal).await
}

fn respond(r: Result<axum::Json<Value>, ApiError>) -> Response {
    match r {
        Ok(json) => json.into_response(),
        Err(e) => e.into_response(),
    }
}

/// `PATCH /api/v1/organizations/{org}` (admins, with a personal token): its name, slug, billing email and the settings
/// new projects start with; fields left out stay as they are. A new slug renames it, and the old one keeps working.
pub async fn update(
    principal: Result<Principal, laravel::Error>,
    laravel::prelude::Params(slug): laravel::prelude::Params<String>,
    body: axum::body::Bytes,
) -> Response {
    respond(update_org(principal, &slug, &body).await)
}

async fn update_org(
    principal: Result<Principal, laravel::Error>,
    slug: &str,
    body: &[u8],
) -> Result<axum::Json<Value>, ApiError> {
    let principal = principal.map_err(|_| unauthorized())?;
    // Read after the token: a request without one is a 401, whatever its body.
    let body: UpdateBody = serde_json::from_slice(body).map_err(|e| ApiError::unreadable(&e))?;
    if !matches!(principal, Principal::User { .. }) {
        return Err(ApiError::forbidden("changing an organization needs a personal access token, not a project token"));
    }
    let (org, role) = find(&principal, slug).await?;
    crate::auth::orgs::need_admin(Role::parse(&role).unwrap_or(Role::Read)).map_err(ApiError::refused)?;
    let change = crate::auth::orgs::Change {
        name: body.name,
        slug: body.slug,
        project_threshold: body.project_threshold,
        project_default_diff_options: body.project_default_diff_options,
        project_comment_when_unchanged: body.project_comment_when_unchanged,
        billing_email: body.billing_email,
        changed_by: principal.user().map(|u| u.name.clone()),
    };
    let org = crate::auth::orgs::change(org.id, change).await.map_err(ApiError::refused)?;
    answer(&org, &role, &principal).await
}
