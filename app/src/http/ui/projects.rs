//! A project in the web app: making one, showing it (builds, tokens, settings, gallery) and changing its settings.

use axum::response::Response;
use laravel::auth::Auth;
use laravel::db;
use laravel::prelude::*;

use crate::http::api::Body;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Result, UiError, member_org, member_project, need, required, respond, rfc3339, signed_in, viewer_project};
use crate::auth::Role;
use crate::domain::projects::{self, Settings, SettingsChange};
use crate::http::api::builds::app_url;
use crate::models::{Project, ProjectToken, User};

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/projects", create_project);
    route.get("/api/ui/orgs/{org}/projects/{project}", show_project);
    route.patch("/api/ui/orgs/{org}/projects/{project}", update_project);
}

/// A build in a project's list, as a member or anyone else reading a public project sees it.
pub(super) fn build_summary(b: &crate::models::Build, member: bool) -> Value {
    json!({
        "number": b.number,
        "name": b.name,
        "branch": b.branch,
        "commit_sha": b.commit_sha,
        "pr_number": b.pr_number,
        "mode": b.mode,
        "environment": b.environment,
        "environment_info": crate::domain::builds::environment_info_for(b, member),
        "state": b.state,
        "review_state": b.review_state,
        "conclusion": b.conclusion,
        "stats": crate::domain::builds::stats(b),
        "created_at": rfc3339(b.created_at),
    })
}

#[derive(Deserialize)]
pub struct CreateProject {
    slug: String,
    name: String,
}

/// `POST /api/ui/orgs/{org}/projects` (admins).
pub async fn create_project(auth: Auth<User>, Params(org): Params<String>, Body(p): Body<CreateProject>) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (org, role) = member_org(&user, &org).await?;
            need(role, Role::Admin, "create projects")?;
            if !projects::valid_slug(&p.slug) {
                return Err(UiError::bad_request(
                    "project slugs use lowercase letters, digits and dashes, and can't be billing",
                ));
            }
            // Today's words for a slug the organization already has.
            let taken = Project::query()
                .filter(Project::organization_id.eq(org.id) & Project::slug.eq(p.slug.as_str()))
                .exists()
                .await?;
            if taken {
                return Err(UiError::bad_request("that name is taken"));
            }
            let project = projects::create(org.id, &p.slug, &p.name).await?.map_err(UiError::bad_request)?;
            Ok(json!({ "slug": project.slug }))
        }
        .await,
    )
}

/// Whether any of the project's builds has had a PDF: PDF settings mean nothing to a project of screenshots and text.
async fn has_documents(project: &Project) -> Result<bool> {
    let id = project.id;
    Ok(db::query!(
        "SELECT EXISTS (SELECT 1 FROM snapshots s JOIN builds b ON b.id = s.build_id \
           WHERE b.project_id = {id} AND s.kind = 'document')"
    )
    .scalar::<bool>()
    .await?
    .unwrap_or(false))
}

/// `GET /api/ui/orgs/{org}/projects/{project}`: its settings, newest 100 builds and, for members, its tokens.
pub async fn show_project(auth: Auth<User>, Params((org, project)): Params<(String, String)>) -> Response {
    respond(
        async {
            let user = signed_in(&auth).await?;
            // Someone looking at a public project they don't belong to sees its builds, not its tokens.
            let viewer = viewer_project(user.as_ref(), &org, &project).await?;
            let (project, member, role) = (&viewer.project, viewer.member, viewer.role);
            let builds: Vec<Value> = crate::domain::builds::recent(project.id, None, false, 100)
                .await?
                .iter()
                .map(|b| build_summary(b, member))
                .collect();
            let tokens: Vec<Value> = if member {
                ProjectToken::query()
                    .filter(ProjectToken::project_id.eq(project.id))
                    .order_by(ProjectToken::id.asc())
                    .get()
                    .await?
                    .into_iter()
                    .map(|t| {
                        json!({
                            "id": t.id, "name": t.name, "prefix": t.token_prefix,
                            "last_used_at": t.last_used_at.map(rfc3339), "created_at": rfc3339(t.created_at),
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let seen_in_ci = if member { projects::repository_seen_in_ci(project).await? } else { None };
            // A GitLab project's webhook: GitLab is parked in the rebuild, so only its URL, without the secret.
            let gitlab_webhook = (project.forge.as_deref() == Some("gitlab")).then(
                || json!({ "url": format!("{}/webhooks/gitlab/{}", api_url(), project.pid), "secret": Value::Null }),
            );
            Ok(json!({
                "project": Settings::from(project), "builds": builds, "tokens": tokens, "role": role,
                "member": member, "public": project.public,
                "repository_seen_in_ci": seen_in_ci,
                "has_documents": has_documents(project).await?,
                "gitlab_webhook": gitlab_webhook,
                "gallery": crate::domain::gallery::public_list(&app_url(), &viewer.org.slug, project).await?,
            }))
        }
        .await,
    )
}

/// The API host's URL (`VISUALCI_API_URL`), else the app's.
fn api_url() -> String {
    let settings = laravel::config();
    let hosts = settings.section::<crate::http::hosts::HostUrls>();
    hosts.api.as_deref().map_or_else(app_url, |u| u.trim_end_matches('/').to_string())
}

/// `PATCH /api/ui/orgs/{org}/projects/{project}` (admins): change its settings. Linking a repository waits for
/// subdomains' `forge::link::link_repository`, as the MCP server's `update_project` does.
pub async fn update_project(
    auth: Auth<User>,
    Params((org, project)): Params<(String, String)>,
    Body(p): Body<SettingsChange>,
) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, role) = member_project(&user, &org, &project).await?;
            need(role, Role::Admin, "change a project's settings")?;
            let mut p = p;
            if let Some(url) = p.repository_url.take()
                && Some(url.trim()) != project.repository_url.as_deref()
            {
                // TODO(subdomains): crate::forge::link::link_repository(project, &user, &url, p.forge_token,
                // p.move_link) once it's ported.
                return Err(UiError::bad_request(match crate::forge::Repository::parse(&url) {
                    Some(repository) => format!("{} isn't set up on this server", repository.forge.label()),
                    None => format!(
                        "{url:?} isn't a repository URL VisualCI knows: https://github.com/owner/name, \
                         https://gitlab.com/group/project, or a project on a GitLab instance this organization added"
                    ),
                }));
            }
            let project = projects::change_settings(project, p).await?.map_err(UiError::bad_request)?;
            Ok(serde_json::to_value(Settings::from(&project)).unwrap_or_default())
        }
        .await,
    )
}
