//! The web app's JSON API for projects, builds, snapshots, reviews and comments (`/api/ui/...`), ported from the Loco
//! server's controller with the same answers, role checks, status codes and error bodies (`{"error",
//! "description"}`). People sign in with the session; the organization, member and token routes are subdomains'
//! (`auth::*`).
//!
//! Who may see what is as today: a project's members see it with their role; anyone, signed in or not, can read a
//! public project (the demo) as `read`, without its tokens, settings or where local builds ran; anything else is a 404,
//! so private projects stay invisible. Changes need a member's role (`member` to review and comment, `admin` for
//! settings).

pub mod build_page;
pub mod builds;
pub mod comments;
pub mod downloads;
pub mod forgejo_projects;
pub mod gitlab_projects;
pub mod history;
pub mod page_exceptions;
pub mod projects;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use laravel::auth::Auth;
use laravel::prelude::*;
use serde_json::json;

use crate::auth::Role;
use crate::models::{Organization, Project, User};

pub fn routes(route: &mut Router) {
    projects::routes(route);
    forgejo_projects::routes(route);
    gitlab_projects::routes(route);
    builds::routes(route);
    history::routes(route);
    comments::routes(route);
    downloads::routes(route);
    page_exceptions::routes(route);
    super::live::ui_routes(route);
}

/// An error as today's server answered it: `{"error": kind, "description": message}` with its status.
#[derive(Debug)]
pub struct UiError {
    status: StatusCode,
    kind: &'static str,
    description: String,
}

impl UiError {
    fn not_found() -> Self {
        Self { status: StatusCode::NOT_FOUND, kind: "not_found", description: "Resource was not found".into() }
    }

    fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            kind: "unauthorized",
            description: "You do not have permission to access this resource".into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_REQUEST, kind: "Bad Request", description: message.into() }
    }

    /// A repository another organization links (`forge::link::LinkedElsewhere`): the settings page offers to move it.
    fn linked_elsewhere(message: impl Into<String>) -> Self {
        Self { status: StatusCode::CONFLICT, kind: "linked_elsewhere", description: message.into() }
    }

    fn too_many_requests(message: impl Into<String>) -> Self {
        Self { status: StatusCode::TOO_MANY_REQUESTS, kind: "too_many_requests", description: message.into() }
    }

    fn server(e: &laravel::Error) -> Self {
        tracing::error!(error = %e, "web app request failed");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            kind: "internal_server_error",
            description: "Internal Server Error".into(),
        }
    }
}

impl From<laravel::Error> for UiError {
    fn from(e: laravel::Error) -> Self {
        Self::server(&e)
    }
}

impl IntoResponse for UiError {
    fn into_response(self) -> Response {
        (self.status, axum::Json(json!({ "error": self.kind, "description": self.description }))).into_response()
    }
}

type Result<T> = std::result::Result<T, UiError>;

/// A handler's answer: its JSON, or the error.
fn respond(result: Result<serde_json::Value>) -> Response {
    match result {
        Ok(v) => axum::Json(v).into_response(),
        Err(e) => e.into_response(),
    }
}

/// The signed-in person, if any.
async fn signed_in(auth: &Auth<User>) -> Result<Option<User>> {
    Ok(auth.user().await?)
}

/// For the stuck alert: someone signed in loading the demo project or one of its builds.
async fn note_demo(user: Option<&User>, org: &str, project: &str) {
    if let Some(user) = user
        && org == crate::domain::demo::ORG
        && project == crate::domain::demo::PROJECT
    {
        crate::onboarding::note(user.id, crate::onboarding::Step::DemoOpened).await;
    }
}

/// The signed-in person, or a 401.
async fn required(auth: &Auth<User>) -> Result<User> {
    signed_in(auth).await?.ok_or_else(UiError::unauthorized)
}

/// A 403 unless `role` is at least `needed`, saying what needs which role.
fn need(role: Role, needed: Role, what: &str) -> Result<()> {
    if role >= needed {
        return Ok(());
    }
    let who = match needed {
        Role::Admin => "an admin",
        Role::Member => "a member (not read-only)",
        Role::Read => "a member",
    };
    Err(UiError {
        status: StatusCode::FORBIDDEN,
        kind: "forbidden",
        description: format!("only {who} of the organization can {what}"),
    })
}

async fn organization(slug: &str) -> Result<Organization> {
    Organization::by_slug(slug).await?.ok_or_else(UiError::not_found)
}

async fn role_of(organization_id: i64, user_id: i64) -> Result<Option<Role>> {
    let role: Option<String> = laravel::db::query!(
        "SELECT role FROM memberships WHERE organization_id = {organization_id} AND user_id = {user_id}"
    )
    .scalar()
    .await?;
    Ok(role.as_deref().and_then(Role::parse))
}

/// The organization, if the person belongs to it (else 404, so slugs don't leak), with their role.
async fn member_org(user: &User, slug: &str) -> Result<(Organization, Role)> {
    let org = organization(slug).await?;
    let role = role_of(org.id, user.id).await?.ok_or_else(UiError::not_found)?;
    Ok((org, role))
}

async fn project_in(org: &Organization, slug: &str) -> Result<Project> {
    Project::live()
        .filter(Project::organization_id.eq(org.id) & Project::slug.eq(slug))
        .first()
        .await?
        .ok_or_else(UiError::not_found)
}

/// The signed-in person and the organization, when they're its admin: else a 401, a 404 or a 403 saying what needs it.
async fn org_admin(auth: &Auth<User>, org: &str, what: &str) -> Result<(User, Organization)> {
    let user = required(auth).await?;
    let (org, role) = member_org(&user, org).await?;
    need(role, Role::Admin, what)?;
    Ok((user, org))
}

/// A member's project, with their role (else 404).
async fn member_project(user: &User, org: &str, project: &str) -> Result<(Organization, Project, Role)> {
    let (org, role) = member_org(user, org).await?;
    let project = project_in(&org, project).await?;
    Ok((org, project, role))
}

/// Who is looking at a project: `member` is false for someone outside the organization reading a public project, who
/// gets `read` and never sees tokens, settings or where local builds ran.
struct Viewer {
    org: Organization,
    project: Project,
    role: Role,
    member: bool,
}

/// A project to look at: a member's, with their role, or a public one (the demo), read-only for anyone else, signed in
/// or not. Anything else is a 404, so private projects stay invisible.
async fn viewer_project(user: Option<&User>, org: &str, project: &str) -> Result<Viewer> {
    let org = organization(org).await?;
    let project = project_in(&org, project).await?;
    let role = match user {
        Some(u) => role_of(org.id, u.id).await?,
        None => None,
    };
    match role {
        Some(role) => Ok(Viewer { org, project, role, member: true }),
        None if project.public => Ok(Viewer { org, project, role: Role::Read, member: false }),
        None => Err(UiError::not_found()),
    }
}

/// A time as today's server wrote it (RFC 3339, `+00:00`).
fn rfc3339(t: laravel::time::Timestamp) -> String {
    t.in_tz("UTC").map(|z| z.strftime("%Y-%m-%dT%H:%M:%S%.f+00:00").to_string()).unwrap_or_default()
}
