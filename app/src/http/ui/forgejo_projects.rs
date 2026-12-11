//! Adding a Codeberg or Forgejo repository from the Add repositories page (sc-8518). One URL makes a project and links
//! it (`forge::link::link_repository` checks everything), or nothing: a refusal says what's missing, such as adding
//! VisualCI's bot as a collaborator, and the page offers to try again.

use axum::response::Response;
use laravel::auth::Auth;
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::json;

use super::{UiError, respond};
use crate::forge::{ForgeKind, Repository, gitlab_add};
use crate::http::api::Body;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/forgejo-projects", add);
}

#[derive(Deserialize)]
pub struct AddForgejoProject {
    url: String,
    /// The token of the organization's user for VisualCI, for a repository on one of its own Forgejos.
    #[serde(default)]
    token: Option<String>,
}

/// The repository a pasted address names: `owner/name` and nothing after it (a page of it copied from the address
/// bar names it too).
#[must_use]
pub fn repository_of(url: &str) -> Option<Repository> {
    let url = url.trim();
    let url = [url.find('?'), url.find('#')].into_iter().flatten().min().map_or(url, |end| &url[..end]);
    let (scheme, rest) = url.split_once("://")?;
    let mut parts = rest.splitn(4, '/');
    let (host, owner, name) = (parts.next()?, parts.next()?, parts.next()?);
    if host.contains('@') {
        return None;
    }
    let url = format!("{scheme}://{host}/{owner}/{name}");
    Repository::parse(&url).filter(|r| r.forge == ForgeKind::Forgejo).or_else(|| Repository::parse_forgejo(&url))
}

/// `POST /api/ui/orgs/{org}/forgejo-projects` (admins): `{state: "linked", project, url}`, or a 400 saying why not.
pub async fn add(auth: Auth<User>, Params(org): Params<String>, Body(p): Body<AddForgejoProject>) -> Response {
    respond(
        async {
            let (user, org) = super::org_admin(&auth, &org, "add projects").await?;
            let repository = repository_of(&p.url)
                .ok_or_else(|| UiError::bad_request("Not a repository's address: https://codeberg.org/owner/name"))?;
            let token = p.token.as_deref().map(str::trim).filter(|t| !t.is_empty());
            match gitlab_add::linked_now(org.id, &user, &repository, token).await {
                Ok(gitlab_add::Added::Linked(p)) => {
                    Ok(json!({ "state": "linked", "project": p.slug, "url": p.repository_url }))
                }
                Ok(gitlab_add::Added::Waiting { .. }) => Err(UiError::bad_request("VisualCI can't reach it yet")),
                Err(e) if e.status().is_client_error() => Err(UiError::bad_request(e.to_string())),
                Err(e) => Err(e.into()),
            }
        }
        .await,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_of_the_repository_names_it() {
        let path = |u: &str| repository_of(u).map(|r| r.url);
        assert_eq!(path("https://codeberg.org/acme/web/pulls/3").as_deref(), Some("https://codeberg.org/acme/web"));
        assert_eq!(path(" https://codeberg.org/acme/web?tab=1 ").as_deref(), Some("https://codeberg.org/acme/web"));
        assert_eq!(path("https://git.example.com/acme/web").as_deref(), Some("https://git.example.com/acme/web"));
        assert_eq!(path("https://evil.com@codeberg.org/acme/web"), None);
        assert_eq!(path("https://codeberg.org/acme"), None);
    }
}
