//! Adding a GitLab project from the Add repositories page (sc-11968): `forge::gitlab_add` in the web app.

use axum::response::Response;
use laravel::auth::Auth;
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Result, UiError, member_project, need, required, respond};
use crate::auth::Role;
use crate::forge::gitlab_add::{self, Added};
use crate::http::api::Body;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/gitlab-projects", add);
    route.post("/api/ui/orgs/{org}/projects/{project}/gitlab-check", check);
}

#[derive(Deserialize)]
pub struct AddGitlabProject {
    url: String,
    /// The project's access token, for a project on one of the organization's own GitLabs.
    #[serde(default)]
    token: Option<String>,
}

/// `POST /api/ui/orgs/{org}/gitlab-projects` (admins): `{state: "linked" | "waiting", project, url}`.
pub async fn add(auth: Auth<User>, Params(org): Params<String>, Body(p): Body<AddGitlabProject>) -> Response {
    respond(
        async {
            let (user, org) = super::org_admin(&auth, &org, "add projects").await?;
            answer(gitlab_add::add(org.id, &user, &p.url, p.token.as_deref()).await)
        }
        .await,
    )
}

/// `POST /api/ui/orgs/{org}/projects/{project}/gitlab-check` (admins): a waiting project's link, tried again.
pub async fn check(auth: Auth<User>, Params((org, project)): Params<(String, String)>) -> Response {
    respond(
        async {
            let user = required(&auth).await?;
            let (_, project, role) = member_project(&user, &org, &project).await?;
            need(role, Role::Admin, "link projects")?;
            answer(gitlab_add::check(project, &user).await)
        }
        .await,
    )
}

/// The answer, or the refusal: ours and `link_repository`'s (linked in another project, say) as 400s.
fn answer(added: laravel::Result<std::result::Result<Added, &'static str>>) -> Result<Value> {
    let added = match added {
        Ok(added) => added.map_err(UiError::bad_request)?,
        Err(e) if e.status().is_client_error() => return Err(UiError::bad_request(e.to_string())),
        Err(e) => return Err(e.into()),
    };
    Ok(match added {
        Added::Linked(p) => json!({ "state": "linked", "project": p.slug, "url": p.repository_url }),
        Added::Waiting { project, url } => json!({ "state": "waiting", "project": project.slug, "url": url }),
    })
}
