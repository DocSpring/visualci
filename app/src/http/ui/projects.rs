//! A project in the web app: making one, showing it (builds, tokens, settings, gallery) and changing its settings.

use axum::response::Response;
use laravel::auth::Auth;
use laravel::db;
use laravel::prelude::*;

use crate::http::api::Body;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Result, UiError, member_project, need, required, respond, rfc3339, signed_in, viewer_project};
use crate::auth::Role;
use crate::domain::projects::{self, Settings, SettingsChange};
use crate::http::api::builds::app_url;
use crate::models::{Project, ProjectToken, User};

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/projects", create_project);
    route.get("/api/ui/orgs/{org}/projects/{project}", show_project);
    route.get("/api/ui/orgs/{org}/projects/{project}/gallery", show_gallery);
    route.patch("/api/ui/orgs/{org}/projects/{project}", update_project);
    route.delete("/api/ui/orgs/{org}/projects/{project}", delete_project);
    route.post("/api/ui/orgs/{org}/projects/{project}/gitlab-webhook", add_gitlab_webhook);
}

/// A build in a project's list, as a member or anyone else reading a public project sees it.
pub(super) fn build_summary(b: &crate::models::Build, member: bool) -> Value {
    json!({
        "number": b.number,
        "name": b.name,
        "branch": b.branch,
        "commit_sha": b.commit_sha,
        "pr_number": b.pr_number,
        // A merge queue build: the pull request its branch was made for, shown in place of the long branch name
        "queued_pr": crate::domain::merge_queue::queued_pr(&b.branch),
        "mode": b.mode,
        "environment": b.environment,
        "environment_info": crate::domain::builds::environment_info_for(b, member),
        "state": b.state,
        "review_state": b.review_state,
        "conclusion": b.conclusion,
        "error_code": b.error_code,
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
            let (_, org) = super::org_admin(&auth, &org, "create projects").await?;
            let project = match projects::create(org.id, &p.slug, &p.name).await? {
                Ok(project) => project,
                Err(projects::Refused::InvalidSlug(m)) => return Err(UiError::bad_request(m)),
                // Today's words for a slug the organization already has (Loco's EntityAlreadyExists).
                Err(projects::Refused::Taken) => return Err(UiError::bad_request("that name is taken")),
            };
            Ok(json!({ "slug": project.slug }))
        }
        .await,
    )
}

/// Whether any of the project's builds has had a PDF: PDF settings mean nothing to a project of screenshots and text.
/// Asked from the project's builds, each probing `snapshots_documents_by_build`: a join from the snapshots side read
/// every project's snapshots (sc-11292).
async fn has_documents(project: &Project) -> Result<bool> {
    let id = project.id;
    Ok(db::query!(
        "SELECT EXISTS (SELECT 1 FROM builds b WHERE b.project_id = {id} \
           AND EXISTS (SELECT 1 FROM snapshots s WHERE s.build_id = b.id AND s.kind = 'document'))"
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
            super::note_demo(user.as_ref(), &org, &project).await;
            // Someone looking at a public project they don't belong to sees its builds, not its tokens.
            let viewer = viewer_project(user.as_ref(), &org, &project).await?;
            let (project, member, role) = (&viewer.project, viewer.member, viewer.role);
            let recent = crate::domain::builds::recent(project.id, None, false, 100).await?;
            // An older build still pending that a newer one on its branch replaced: "covered by #N", not "needs review"
            let replaced = crate::domain::waiting::replaced_by(&recent).await?;
            let builds: Vec<Value> = recent
                .iter()
                .map(|b| {
                    let mut summary = build_summary(b, member);
                    summary["replaced_by"] = json!(replaced.get(&b.id));
                    summary
                })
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
            let ci_build_seen = member && crate::auth::setup::ci_build_seen_in(None, Some(project.id)).await?;
            // A linked GitLab project's webhook: its URL, and its secret for admins (made the first time one looks). None
            // while it isn't linked (a link a sync lost, or waiting for the bot): it couldn't be added then
            let linked = project.forge_installation.is_some();
            let gitlab_webhook = if linked && project.forge.as_deref() == Some("gitlab") {
                let secret =
                    if role == Role::Admin { Some(crate::forge::gitlab_webhook::secret(project).await?) } else { None };
                Some(json!({ "url": crate::forge::gitlab_webhook::url(project), "secret": secret }))
            } else {
                None
            };
            // A Forgejo repository's: the same, and where an admin adds it with one click (`auth::forgejo_hooks`)
            let forgejo_webhook = if linked && project.forge.as_deref() == Some("forgejo") {
                let secret =
                    if role == Role::Admin { Some(crate::forge::gitlab_webhook::secret(project).await?) } else { None };
                let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
                let setup_url = (role == Role::Admin)
                    .then(|| format!("/auth/forgejo-hooks?org={}&project={}", enc(&viewer.org.slug), enc(&project.slug)));
                Some(json!({ "url": crate::forge::forgejo_webhook::url(project), "secret": secret, "setup_url": setup_url }))
            } else {
                None
            };
            // Read again when a secret was just made or replaced (replacing one clears `forge_webhook_at`)
            let reread = match gitlab_webhook.as_ref().or(forgejo_webhook.as_ref()) {
                Some(_) if role == Role::Admin => Some(Project::find_or_fail(project.id).await?),
                _ => None,
            };
            let project = reread.as_ref().unwrap_or(project);
            Ok(json!({
                "project": Settings::shown_to(project, member).await?, "builds": builds, "tokens": tokens, "role": role,
                "member": member, "public": project.public,
                "repository_seen_in_ci": seen_in_ci,
                // False while every build was sent by hand (an agent over MCP, a laptop): the page still offers CI
                "ci_build_seen": ci_build_seen,
                "has_documents": has_documents(project).await?,
                "gitlab_webhook": gitlab_webhook,
                "forgejo_webhook": forgejo_webhook,
            }))
        }
        .await,
    )
}

/// `GET /api/ui/orgs/{org}/projects/{project}/gallery` (members): what the project makes public, for its Settings tab.
/// Its own read, not part of the project's: a big gallery's list is 158 KB of JSON, built and sent on every view of
/// the project's pages before (sc-11292).
pub async fn show_gallery(auth: Auth<User>, Params((org, project)): Params<(String, String)>) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (org, project, _) = member_project(&user, &org, &project).await?;
            Ok(crate::domain::gallery::public_list(&app_url(), &org.slug, &project).await?)
        }
        .await,
    )
}

/// The API host's URL (`VISUALCI_API_URL`), else the app's.
pub(crate) fn api_url() -> String {
    let settings = laravel::config();
    let hosts = settings.section::<crate::config::HostUrls>();
    hosts.api.as_deref().map_or_else(app_url, |u| u.trim_end_matches('/').to_string())
}

/// The signed-in user and the project, when they're its organization's admin (`what` they may do, for the 403).
pub(crate) async fn as_admin(auth: &Auth<User>, org: &str, project: &str, what: &str) -> Result<(User, Project)> {
    let user = required(auth).await?;
    let (_, project, role) = member_project(&user, org, project).await?;
    need(role, Role::Admin, what)?;
    Ok((user, project))
}

/// `PATCH /api/ui/orgs/{org}/projects/{project}` (admins): change its settings, linking (or unlinking) its repository
/// first when `repository_url` changes (`forge::link::link_repository`).
pub async fn update_project(
    auth: Auth<User>,
    Params((org, project)): Params<(String, String)>,
    Body(p): Body<SettingsChange>,
) -> Response {
    respond(
        async {
            let (user, project) = as_admin(&auth, &org, &project, "change a project's settings").await?;
            let mut p = p;
            let mut project = project;
            if let Some(url) = p.repository_url.take()
                && !crate::forge::open_source_refresh::same_link(&project, &url).await?
            {
                // The forge must agree: `by` maintains the repository there, and VisualCI can reach it. Its refusals
                // are today's 400s.
                project = match crate::forge::link::link_repository(
                    project,
                    &user,
                    &url,
                    p.forge_token.as_deref(),
                    p.move_link,
                )
                .await
                {
                    Ok(linked) => linked,
                    // An option, not a mistake: the page shows a note by the field with a button to move it
                    Err(e) => {
                        if let Some(l) = e.downcast_ref::<crate::forge::link::LinkedElsewhere>() {
                            return Err(UiError::linked_elsewhere(format!(
                                "{} is linked to {}. A repository belongs to one organization.",
                                l.path, l.name
                            )));
                        }
                        if e.status().is_client_error() {
                            return Err(UiError::bad_request(e.to_string()));
                        }
                        return Err(e.into());
                    }
                };
            }
            let project = projects::change_settings(project, Some(user.id), p).await?.map_err(UiError::bad_request)?;
            Ok(serde_json::to_value(Settings::of(&project).await?).unwrap_or_default())
        }
        .await,
    )
}

#[derive(Deserialize)]
pub struct DeleteProject {
    /// The project's name, typed to confirm.
    confirm: String,
}

/// `DELETE /api/ui/orgs/{org}/projects/{project}` (admins; a member gets a 403, anyone else a 404): delete it, with
/// its name typed to confirm. It's hidden everywhere at once and purged 7 days later
/// (`domain::project_deletion`).
pub async fn delete_project(
    auth: Auth<User>,
    Params((org, project)): Params<(String, String)>,
    Body(p): Body<DeleteProject>,
) -> Response {
    respond(
        async {
            let (user, project) = as_admin(&auth, &org, &project, "delete a project").await?;
            if p.confirm.trim() != project.name.trim() {
                return Err(UiError::bad_request("type the project's name to delete it"));
            }
            crate::domain::project_deletion::delete(&project, &user).await?;
            Ok(json!({ "deleted": project.slug }))
        }
        .await,
    )
}

/// `POST /api/ui/orgs/{org}/projects/{project}/gitlab-webhook` (admins): VisualCI's GitLab bot adds the project's
/// webhook, or updates its secret, when it's a Maintainer there; a 400 says what to do otherwise.
pub async fn add_gitlab_webhook(auth: Auth<User>, Params((org, project)): Params<(String, String)>) -> Response {
    respond(
        async {
            let (_, project) = as_admin(&auth, &org, &project, "set up a project's webhook").await?;
            crate::forge::gitlab_webhook::add_hook(&project).await?.map_err(UiError::bad_request)?;
            let project = Project::find_or_fail(project.id).await?;
            Ok(serde_json::to_value(Settings::of(&project).await?).unwrap_or_default())
        }
        .await,
    )
}
