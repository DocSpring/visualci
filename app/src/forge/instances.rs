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
use laravel::auth::social;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::models::{GitlabInstance, User};

pub fn routes(route: &mut Router) {
    route.get("/api/ui/orgs/{org}/gitlab-instances", list);
    route.post("/api/ui/orgs/{org}/gitlab-instances", add);
    route.delete("/api/ui/orgs/{org}/gitlab-instances/{id}", remove);
}

/// A self-managed instance's base URL, normalised: `https://gitlab.example.com`. `allow_http` lets a server outside
/// production use http, and `allow_ip` an IP address (only with `VISUALCI_FORGE_PRIVATE_ADDRESSES=1`, a development
/// server's local GitLab: an address never goes through the resolver's public-only check). `None` for anything else,
/// gitlab.com included (VisualCI's own).
#[must_use]
pub fn normalise_base(input: &str, allow_http: bool, allow_ip: bool) -> Option<String> {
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
        || host == "gitlab.com"
        || host.ends_with(".gitlab.com")
        || ip_literal && !allow_ip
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
    let found: Option<GitlabInstance> =
        db::query!("SELECT * FROM gitlab_instances WHERE organization_id = {organization_id} AND base_url = {base}")
            .select_one_as()
            .await?;
    Ok(found)
}

/// An organization's instances, oldest first.
///
/// # Errors
/// On a database error.
pub async fn for_organization(organization_id: i64) -> laravel::Result<Vec<GitlabInstance>> {
    let all: Vec<GitlabInstance> =
        db::query!("SELECT * FROM gitlab_instances WHERE organization_id = {organization_id} ORDER BY id")
            .select_as()
            .await?;
    Ok(all)
}

/// An instance by its pid, for sign-in.
///
/// # Errors
/// On a database error.
pub async fn by_pid(pid: &laravel::str::Uuid) -> laravel::Result<Option<GitlabInstance>> {
    let pid = pid.to_string();
    let found: Option<GitlabInstance> =
        db::query!("SELECT * FROM gitlab_instances WHERE pid = {pid}::uuid").select_one_as().await?;
    Ok(found)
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
    let base = normalise_base(base_url, allow_http, super::outbound::private_allowed()).ok_or_else(|| {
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

/// `GET /api/ui/orgs/{org}/gitlab-instances`: the organization's instances (admins), with each one's callback URL for
/// its OAuth application.
pub async fn list(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _) = crate::auth::invitations::admin_org(&user, &org, "see the GitLab instances").await?;
    Ok(Json(json!({ "gitlab_instances": json_for(org_id).await?, "enabled": enabled() })))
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

/// The instance a sign-in path names (`/auth/gitlab-<instance id>`): `None` for any other forge name, a 404 when no
/// instance has that ID.
///
/// # Errors
/// That, and database errors.
pub async fn named(forge: &str) -> laravel::Result<Option<GitlabInstance>> {
    let Some(pid) = forge.strip_prefix("gitlab-") else { return Ok(None) };
    let pid = laravel::str::Uuid::parse_str(pid).map_err(|_| laravel::abort(404))?;
    Ok(Some(by_pid(&pid).await?.ok_or_else(|| laravel::abort_with(404, "that GitLab sign-in isn't set up"))?))
}

/// Where the instance sends someone back after they authorise VisualCI's OAuth application there.
#[must_use]
pub fn callback_url(instance: &GitlabInstance) -> String {
    format!("{}/auth/gitlab-{}/callback", laravel::config().app.url.trim_end_matches('/'), instance.pid)
}

/// The instance's authorization URL for a sign-in, with its state and PKCE challenge (S256 of `verifier`).
#[must_use]
pub fn authorize_url(instance: &GitlabInstance, state: &str, verifier: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
    let mut url = url::Url::parse(&format!("{}/oauth/authorize", instance.base_url)).expect("a normalised base URL");
    url.query_pairs_mut()
        .append_pair("client_id", &instance.client_id)
        .append_pair("redirect_uri", &callback_url(instance))
        .append_pair("response_type", "code")
        .append_pair("scope", "read_user read_api")
        .append_pair("state", state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    url.into()
}

/// Finish a sign-in at an instance: exchange the code for a token, and read the person's profile, as social login
/// does for the configured forges. Requests go through [`super::outbound`].
///
/// # Errors
/// 400s when the instance's secret can't be read here or the instance refuses the code; connection errors.
pub async fn profile(instance: &GitlabInstance, code: &str, verifier: &str) -> laravel::Result<social::User> {
    let base = instance.base_url.as_str();
    let secret = crate::secrets::decrypt(&instance.client_secret_enc)
        .ok_or_else(|| laravel::abort_with(400, format!("sign-in with {base} isn't configured on this server")))?;
    let exchange = laravel::http::client::post(format!("{base}/oauth/token")).accept_json().form(json!({
        "client_id": instance.client_id, "client_secret": secret, "code": code,
        "grant_type": "authorization_code", "redirect_uri": callback_url(instance), "code_verifier": verifier,
    }));
    let (status, token) = super::outbound::send_json(exchange, base).await?;
    let access = token["access_token"].as_str().filter(|_| (200..300).contains(&status)).ok_or_else(|| {
        tracing::warn!(base, status, "a GitLab instance refused a sign-in's code");
        laravel::abort_with(400, format!("{base} refused the sign-in; try again"))
    })?;
    let (status, user) = super::outbound::get_json(base, access, "/api/v4/user").await?;
    if !(200..300).contains(&status) || user["id"].as_i64().is_none() {
        return Err(laravel::abort_with(400, format!("{base} didn't say who signed in (HTTP {status})")));
    }
    // GitLab lists a person's addresses only once their account is confirmed, so the primary one counts then
    let confirmed = !user["confirmed_at"].is_null();
    Ok(social::User {
        provider: social::Provider::from(format!("gitlab-{}", instance.pid)),
        id: user["id"].as_i64().map(|i| i.to_string()).unwrap_or_default(),
        name: user["name"].as_str().map(str::to_owned),
        nickname: user["username"].as_str().map(str::to_owned),
        email: user["email"].as_str().map(|address| social::Email { address: address.to_owned(), verified: confirmed }),
        avatar: user["avatar_url"].as_str().map(str::to_owned),
        token: social::Token {
            access: access.to_string(),
            refresh: token["refresh_token"].as_str().map(str::to_owned),
            expires_at: None,
            scopes: Vec::new(),
        },
        raw: user,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_instance_urls() {
        assert_eq!(
            normalise_base("https://GitLab.Example.com/", false, false).as_deref(),
            Some("https://gitlab.example.com")
        );
        assert_eq!(
            normalise_base("https://git.example.com:8443", false, false).as_deref(),
            Some("https://git.example.com:8443")
        );
        assert_eq!(normalise_base("http://git.example.com", false, false), None, "https only");
        assert_eq!(normalise_base("http://localhost:5196", true, false).as_deref(), Some("http://localhost:5196"));
        assert_eq!(normalise_base("https://git.example.com/gitlab", false, false), None, "no relative URL root");
        assert_eq!(normalise_base("https://gitlab.com", false, false), None, "gitlab.com is VisualCI's own");
        assert_eq!(normalise_base("not a url", false, false), None);
        for ip in ["https://10.0.0.5", "https://127.0.0.1:8443", "https://[::1]", "https://169.254.169.254"] {
            assert_eq!(normalise_base(ip, false, false), None, "{ip}: an address, not a name");
            assert_eq!(
                normalise_base(&ip.replace("https", "http"), true, false),
                None,
                "{ip}: not even off production"
            );
        }
        assert!(normalise_base("http://10.0.0.5:8080", true, true).is_some(), "with private addresses allowed");
        assert_eq!(
            normalise_base("https://mygitlab.com", false, false).as_deref(),
            Some("https://mygitlab.com"),
            "only gitlab.com itself and its subdomains are VisualCI's"
        );
        assert_eq!(normalise_base("https://eu.gitlab.com", false, false), None);
    }
}
