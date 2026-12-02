//! Self-managed GitLab instances (sc-8900, the forge side), ported from today's `models::gitlab_instances`: an
//! organization's admin registers the instance's base URL and an OAuth application made on it, whose secret is stored
//! encrypted. People then sign in at `/auth/gitlab-<instance id>`, and the organization's projects there link with an
//! access token its admin pastes.
//!
//! - `POST /api/ui/orgs/{org}/gitlab-instances` adds one, or replaces its OAuth application (admins);
//! - `DELETE /api/ui/orgs/{org}/gitlab-instances/{id}` removes one (admins): its projects stay linked but stop
//!   reaching it.
//!
//! Both answer with the organization's instances, as [`json_for`] gives them (the organization's page shows them
//! too).

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{GitlabInstance, User};

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/gitlab-instances", add);
    route.delete("/api/ui/orgs/{org}/gitlab-instances/{id}", remove);
}

/// A self-managed instance's base URL, normalised: `https://gitlab.example.com` (http, or an IP address, only for a
/// development server's local GitLab). `None` for anything else, gitlab.com included (VisualCI's own).
#[must_use]
pub fn normalise_base(input: &str, allow_http: bool) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    let url = url::Url::parse(s).ok()?;
    let ok_scheme = url.scheme() == "https" || (allow_http && url.scheme() == "http");
    let host = url.host_str()?.to_ascii_lowercase();
    // An IP address never goes through the resolver that keeps requests to public addresses (`forge::outbound`), so
    // only a name is accepted
    let ip_literal = !matches!(url.host(), Some(url::Host::Domain(_)));
    if !ok_scheme
        || url.path() != "/" && !url.path().is_empty()
        || url.query().is_some()
        || host.ends_with("gitlab.com")
        || ip_literal && !allow_http
    {
        return None;
    }
    Some(match url.port() {
        Some(p) => format!("{}://{host}:{p}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    })
}

/// The organization's instance at a base URL.
///
/// # Errors
/// On a database error.
pub async fn for_site(organization_id: i64, base_url: &str) -> laravel::Result<Option<GitlabInstance>> {
    let base = base_url.trim_end_matches('/').to_ascii_lowercase();
    db::query!("SELECT * FROM gitlab_instances WHERE organization_id = {organization_id} AND base_url = {base}")
        .select_one_as()
        .await
}

/// An organization's instances, oldest first.
///
/// # Errors
/// On a database error.
pub async fn for_organization(organization_id: i64) -> laravel::Result<Vec<GitlabInstance>> {
    db::query!("SELECT * FROM gitlab_instances WHERE organization_id = {organization_id} ORDER BY id").select_as().await
}

/// An instance by its pid, for sign-in.
///
/// # Errors
/// On a database error.
pub async fn by_pid(pid: &laravel::str::Uuid) -> laravel::Result<Option<GitlabInstance>> {
    let pid = pid.to_string();
    db::query!("SELECT * FROM gitlab_instances WHERE pid = {pid}::uuid").select_one_as().await
}

/// The organization's instances as its page shows them: where people sign in, and the callback URL its OAuth
/// application needs.
///
/// # Errors
/// On a database error.
pub async fn json_for(organization_id: i64) -> laravel::Result<Vec<Value>> {
    let app = laravel::config().app.url.trim_end_matches('/').to_string();
    Ok(for_organization(organization_id)
        .await?
        .iter()
        .map(|i| {
            json!({
                "id": i.pid, "base_url": i.base_url, "client_id": i.client_id,
                "sign_in_url": format!("/auth/gitlab-{}", i.pid),
                "callback_url": format!("{app}/auth/gitlab-{}/callback", i.pid),
                "created_at": i.created_at.to_string(),
            })
        })
        .collect())
}

/// Whether instances can be added here: a server without `VISUALCI_SECRETS_KEY` can't store their secrets.
#[must_use]
pub fn enabled() -> bool {
    crate::secrets::encrypt("probe").is_some()
}

#[laravel::input]
#[validate(authenticated)]
pub struct NewInstance {
    /// `https://gitlab.example.com`.
    #[validate(required)]
    base_url: String,
    /// The OAuth application's ID and secret.
    #[validate(required)]
    client_id: String,
    #[validate(required)]
    client_secret: String,
}

/// Register an instance for an organization, or replace its OAuth application. Errors are 422s saying what's wrong.
///
/// # Errors
/// Those, and database errors.
pub async fn upsert(
    organization_id: i64,
    base_url: &str,
    client_id: &str,
    client_secret: &str,
    by: i64,
) -> laravel::Result<GitlabInstance> {
    let allow_http = !laravel::config().app.env.is_production();
    let base = normalise_base(base_url, allow_http).ok_or_else(|| {
        laravel::abort_with(
            422,
            "the instance's URL is its https:// address with no path, like https://gitlab.example.com",
        )
    })?;
    let (client_id, client_secret) = (client_id.trim(), client_secret.trim());
    if client_id.is_empty() || client_secret.is_empty() {
        return Err(laravel::abort_with(422, "the OAuth application's ID and secret are both needed"));
    }
    let secret = crate::secrets::encrypt(client_secret)
        .ok_or_else(|| laravel::abort_with(422, "this server can't store secrets (no VISUALCI_SECRETS_KEY)"))?;
    let pid = laravel::str::uuid7().to_string();
    db::query!(
        "INSERT INTO gitlab_instances (pid, organization_id, base_url, client_id, client_secret_enc, created_by) \
         VALUES ({pid}::uuid, {organization_id}, {base}, {client_id}, {secret}, {by}) \
         ON CONFLICT (organization_id, base_url) DO UPDATE SET client_id = EXCLUDED.client_id, \
           client_secret_enc = EXCLUDED.client_secret_enc, updated_at = now() \
         RETURNING *"
    )
    .select_one_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("no instance row"))
}

/// `POST /api/ui/orgs/{org}/gitlab-instances`: add an instance (admins). The OAuth application's callback URL is only
/// known afterwards, so its admin registers the instance with any callback, then edits it.
pub async fn add(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
    Valid(p): Valid<NewInstance>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _) = crate::auth::invitations::admin_org(&user, &org, "add a GitLab instance").await?;
    let instance = upsert(org_id, &p.base_url, &p.client_id, &p.client_secret, user.id).await?;
    tracing::info!(organization_id = org_id, base_url = instance.base_url, by = user.id, "GitLab instance added");
    Ok(Json(json!({ "gitlab_instances": json_for(org_id).await? })))
}

/// `DELETE /api/ui/orgs/{org}/gitlab-instances/{id}`: remove an instance (admins).
pub async fn remove(
    Authenticated(user): Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _) = crate::auth::invitations::admin_org(&user, &org, "remove a GitLab instance").await?;
    let pid = laravel::str::Uuid::parse_str(&id).map_err(|_| laravel::abort(404))?.to_string();
    db::query!("DELETE FROM gitlab_instances WHERE organization_id = {org_id} AND pid = {pid}::uuid").delete().await?;
    Ok(Json(json!({ "gitlab_instances": json_for(org_id).await? })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_instance_urls() {
        assert_eq!(normalise_base("https://GitLab.Example.com/", false).as_deref(), Some("https://gitlab.example.com"));
        assert_eq!(
            normalise_base("https://git.example.com:8443", false).as_deref(),
            Some("https://git.example.com:8443")
        );
        assert_eq!(normalise_base("http://git.example.com", false), None, "https only");
        assert_eq!(normalise_base("http://localhost:5196", true).as_deref(), Some("http://localhost:5196"));
        assert_eq!(normalise_base("https://git.example.com/gitlab", false), None, "no relative URL root");
        assert_eq!(normalise_base("https://gitlab.com", false), None, "gitlab.com is VisualCI's own");
        assert_eq!(normalise_base("not a url", false), None);
        for ip in ["https://10.0.0.5", "https://127.0.0.1:8443", "https://[::1]", "https://169.254.169.254"] {
            assert_eq!(normalise_base(ip, false), None, "{ip}: an address, not a name");
        }
    }
}
