//! Self-managed GitLab instances (sc-12318, from PR #96), and Forgejo or Gitea servers (sc-8518): an organization's
//! admin registers its server's base URL and an OAuth application made there, whose secret is sealed with the app key.
//! People then sign in, or link their account, at `/auth/gitlab-<instance id>` or `/auth/forgejo-<instance id>`
//! ([`authorize_url`], [`profile`]): social login's providers are fixed at boot, so
//! these run the OAuth code flow with PKCE themselves. Every request to an instance goes through `forge::outbound`
//! (public addresses only, no redirects, time and size limits): any organization's admin can name one.
//!
//! - `GET /api/ui/orgs/{org}/gitlab-instances` lists them (admins), with each one's callback URL;
//! - `POST` adds one, or replaces its OAuth application (admins);
//! - `DELETE …/{id}` removes one (admins).
//!
//! Each answers with the organization's instances, as [`json_for`] gives them; the organization's page shows them too.

use laravel::auth::Authenticated;
use laravel::auth::social;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::ForgeKind;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.get("/api/ui/orgs/{org}/gitlab-instances", list);
    route.post("/api/ui/orgs/{org}/gitlab-instances", add);
    route.delete("/api/ui/orgs/{org}/gitlab-instances/{id}", remove);
}

/// A registered instance.
#[derive(Debug, Clone)]
pub struct Instance {
    pub id: i64,
    pub pid: String,
    pub organization_id: i64,
    /// GitLab, or Forgejo (Gitea too).
    pub forge: ForgeKind,
    /// `https://gitlab.example.com`, as [`normalise_base`] gives it.
    pub base_url: String,
    pub client_id: String,
    client_secret_enc: String,
}

impl Instance {
    /// The OAuth application's secret, unsealed.
    ///
    /// # Errors
    /// A 400 when it was sealed with an app key that's gone.
    pub fn client_secret(&self) -> laravel::Result<String> {
        laravel::crypt::decrypt_string(&self.client_secret_enc)
            .map_err(|_| laravel::abort_with(400, format!("sign-in with {} needs setting up again", self.base_url)))
    }

    fn from_row(r: &db::AnyRow) -> laravel::Result<Self> {
        Ok(Self {
            id: r.try_get("id")?,
            pid: r.try_get("pid")?,
            organization_id: r.try_get("organization_id")?,
            forge: ForgeKind::parse(&r.try_get::<String>("forge")?).unwrap_or(ForgeKind::Gitlab),
            base_url: r.try_get("base_url")?,
            client_id: r.try_get("client_id")?,
            client_secret_enc: r.try_get("client_secret_enc")?,
        })
    }
}

/// A self-managed instance's base URL, normalised: `https://gitlab.example.com`. `allow_http` lets a server outside
/// production use http, and `allow_ip` an IP address (only with `VISUALCI_FORGE_PRIVATE_ADDRESSES=1`, a development
/// server's local GitLab: an address never goes through the resolver's public-only check). `None` for anything else,
/// gitlab.com, codeberg.org and their subdomains included (VisualCI's own).
#[must_use]
pub fn normalise_base(input: &str, allow_http: bool, allow_ip: bool) -> Option<String> {
    let s = input.trim().trim_end_matches('/');
    let url = url::Url::parse(s).ok()?;
    let ok_scheme = url.scheme() == "https" || (allow_http && url.scheme() == "http");
    let host = url.host_str()?.to_ascii_lowercase();
    let ip_literal = !matches!(url.host(), Some(url::Host::Domain(_)));
    if !ok_scheme
        || url.path() != "/" && !url.path().is_empty()
        || url.query().is_some()
        || !url.username().is_empty()
        || host == "gitlab.com"
        || host.ends_with(".gitlab.com")
        || host == "codeberg.org"
        || host.ends_with(".codeberg.org")
        || ip_literal && !allow_ip
    {
        return None;
    }
    Some(match url.port() {
        Some(p) => format!("{}://{host}:{p}", url.scheme()),
        None => format!("{}://{host}", url.scheme()),
    })
}

/// An organization's instances, oldest first.
///
/// # Errors
/// On a database error.
pub async fn for_organization(organization_id: i64) -> laravel::Result<Vec<Instance>> {
    let rows = db::query!(
        "SELECT id, pid::text AS pid, organization_id, forge, base_url, client_id, client_secret_enc FROM gitlab_instances WHERE organization_id = {organization_id} ORDER BY id"
    )
    .select()
    .await?;
    rows.iter().map(Instance::from_row).collect()
}

/// The organization's instance at a base URL.
///
/// # Errors
/// On a database error.
pub async fn for_site(organization_id: i64, base_url: &str) -> laravel::Result<Option<Instance>> {
    let base = base_url.trim_end_matches('/').to_ascii_lowercase();
    let row = db::query!(
        "SELECT id, pid::text AS pid, organization_id, forge, base_url, client_id, client_secret_enc FROM gitlab_instances WHERE organization_id = {organization_id} AND base_url = {base}"
    )
    .select_one()
    .await?;
    row.as_ref().map(Instance::from_row).transpose()
}

/// Where the instance sends someone back after they authorise VisualCI's OAuth application there.
#[must_use]
pub fn callback_url(instance: &Instance) -> String {
    format!("{}/auth/{}/callback", crate::http::api::builds::app_url().trim_end_matches('/'), sign_in_name(instance))
}

/// The instance's sign-in name: `gitlab-<id>` or `forgejo-<id>`.
#[must_use]
pub fn sign_in_name(instance: &Instance) -> String {
    format!("{}-{}", instance.forge.as_str(), instance.pid)
}

/// The organization's instances as its page shows them: where people sign in, and the callback URL its OAuth
/// application needs.
///
/// # Errors
/// On a database error.
pub async fn json_for(organization_id: i64) -> laravel::Result<Vec<Value>> {
    Ok(for_organization(organization_id)
        .await?
        .iter()
        .map(|i| {
            json!({
                "id": i.pid, "forge": i.forge.as_str(), "base_url": i.base_url, "client_id": i.client_id,
                "sign_in_url": format!("/auth/{}", sign_in_name(i)), "callback_url": callback_url(i),
            })
        })
        .collect())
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
    /// `gitlab` (the default) or `forgejo`, for Forgejo and Gitea.
    forge: Option<String>,
}

/// `POST /api/ui/orgs/{org}/gitlab-instances`: add an instance, or replace its OAuth application (admins). Its callback
/// URL is only known afterwards, so the admin makes the application with any callback, then edits it.
pub async fn add(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
    Valid(p): Valid<NewInstance>,
) -> laravel::Result<Json<Value>> {
    let forge = match p.forge.as_deref().map(str::trim) {
        None | Some("" | "gitlab") => ForgeKind::Gitlab,
        Some("forgejo" | "gitea") => ForgeKind::Forgejo,
        Some(_) => return Err(laravel::abort_with(422, "A server is GitLab or Forgejo (Gitea counts as Forgejo)")),
    };
    let name = server_name(forge);
    let (org_id, _) = crate::auth::invitations::admin_org(&user, &org, &format!("add a {name}")).await?;
    let allow_http = !laravel::config().app.env.is_production();
    let base = normalise_base(&p.base_url, allow_http, super::outbound::private_allowed()).ok_or_else(|| {
        let example = if forge == ForgeKind::Gitlab { "gitlab" } else { "git" };
        laravel::abort_with(422, format!("Your {name}'s address, with no path, like https://{example}.example.com"))
    })?;
    // One server is one forge: a base URL added as GitLab can't come back as Forgejo with its projects linked
    if let Some(existing) = for_site(org_id, &base).await?
        && existing.forge != forge
    {
        return Err(laravel::abort_with(
            422,
            format!("{base} is added as {} already: remove it first", server_name(existing.forge)),
        ));
    }
    let (client_id, secret) = (p.client_id.trim(), p.client_secret.trim());
    if client_id.is_empty() || secret.is_empty() {
        return Err(laravel::abort_with(422, "The application's ID and secret are both needed"));
    }
    let sealed = laravel::crypt::encrypt_string(secret).map_err(|e| laravel::Error::msg(e.to_string()))?;
    let (pid, by, forge_name) = (laravel::str::uuid7().to_string(), user.id, forge.as_str());
    db::query!(
        "INSERT INTO gitlab_instances (pid, organization_id, forge, base_url, client_id, client_secret_enc, created_by) \
         VALUES ({pid}::uuid, {org_id}, {forge_name}, {base}, {client_id}, {sealed}, {by}) \
         ON CONFLICT (organization_id, base_url) DO UPDATE SET client_id = EXCLUDED.client_id, \
           client_secret_enc = EXCLUDED.client_secret_enc, updated_at = now()"
    )
    .statement()
    .await?;
    tracing::info!(organization_id = org_id, base_url = base, by, forge = forge_name, "forge instance added");
    Ok(Json(json!({ "gitlab_instances": json_for(org_id).await? })))
}

/// What people call a server of this forge.
#[must_use]
pub const fn server_name(forge: ForgeKind) -> &'static str {
    match forge {
        ForgeKind::Forgejo => "Forgejo",
        _ => "GitLab",
    }
}

/// `GET /api/ui/orgs/{org}/gitlab-instances`: the organization's instances (admins).
pub async fn list(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _) = crate::auth::invitations::admin_org(&user, &org, "see its GitLabs").await?;
    Ok(Json(json!({ "gitlab_instances": json_for(org_id).await? })))
}

/// `DELETE /api/ui/orgs/{org}/gitlab-instances/{id}`: remove an instance (admins). Accounts linked there stay, and
/// sign in there no more; the organization's projects on it are unlinked, their tokens forgotten.
pub async fn remove(
    Authenticated(user): Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
) -> laravel::Result<Json<Value>> {
    let (org_id, _) = crate::auth::invitations::admin_org(&user, &org, "remove a server").await?;
    let pid = laravel::str::Uuid::parse_str(&id).map_err(|_| laravel::abort(404))?.to_string();
    let removed = db::query!(
        "DELETE FROM gitlab_instances WHERE organization_id = {org_id} AND pid = {pid}::uuid RETURNING base_url, forge"
    )
    .select_one()
    .await?;
    if let Some(row) = removed {
        let (base, forge): (String, String) = (row.try_get("base_url")?, row.try_get("forge")?);
        let (token, prefix) = (super::gitlab_access::TOKEN, format!("{base}/"));
        let linked = db::query!(
            "SELECT id FROM projects WHERE organization_id = {org_id} AND forge = {forge} \
               AND forge_installation = {token} AND starts_with(lower(repository_url), {prefix})"
        )
        .select()
        .await?;
        for row in linked {
            super::sync::unlink(row.try_get("id")?).await?;
        }
    }
    Ok(Json(json!({ "gitlab_instances": json_for(org_id).await? })))
}

/// The instance a sign-in path names (`gitlab-<instance id>`, `forgejo-<instance id>`): `None` for any other forge
/// name, a 404 when no instance of that forge has that ID.
///
/// # Errors
/// That, and database errors.
pub async fn named(forge: &str) -> laravel::Result<Option<Instance>> {
    let Some((kind, pid)) = forge.split_once('-').filter(|(kind, _)| matches!(*kind, "gitlab" | "forgejo")) else {
        return Ok(None);
    };
    let pid = laravel::str::Uuid::parse_str(pid).map_err(|_| laravel::abort(404))?.to_string();
    let row = db::query!("SELECT id, pid::text AS pid, organization_id, forge, base_url, client_id, client_secret_enc FROM gitlab_instances WHERE pid = {pid}::uuid AND forge = {kind}").select_one().await?;
    let row = row.ok_or_else(|| laravel::abort_with(404, "that sign-in isn't set up"))?;
    Ok(Some(Instance::from_row(&row)?))
}

/// The instance's authorization URL for a sign-in, with its state and PKCE challenge (S256 of `verifier`).
#[must_use]
pub fn authorize_url(instance: &Instance, state: &str, verifier: &str) -> String {
    use base64::Engine;
    use sha2::Digest;
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(verifier.as_bytes()));
    let (path, scope) = match instance.forge {
        ForgeKind::Forgejo => ("/login/oauth/authorize", super::forgejo::SIGN_IN_SCOPES.join(" ")),
        _ => ("/oauth/authorize", "read_user read_api".to_string()),
    };
    let mut url = url::Url::parse(&format!("{}{path}", instance.base_url)).expect("a normalised base URL");
    url.query_pairs_mut()
        .append_pair("client_id", &instance.client_id)
        .append_pair("redirect_uri", &callback_url(instance))
        .append_pair("response_type", "code")
        .append_pair("scope", &scope)
        .append_pair("state", state)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256");
    url.into()
}

/// Finish a sign-in at an instance: exchange the code for a token and read the person's profile, as social login does
/// for the configured forges.
///
/// # Errors
/// 400s when the instance's secret doesn't open here or the instance refuses the code; connection errors.
pub async fn profile(instance: &Instance, code: &str, verifier: &str) -> laravel::Result<social::User> {
    let base = instance.base_url.as_str();
    let secret = laravel::crypt::decrypt_string(&instance.client_secret_enc)
        .map_err(|_| laravel::abort_with(400, format!("sign-in with {base} needs setting up again")))?;
    let token_path = if instance.forge == ForgeKind::Forgejo { "/login/oauth/access_token" } else { "/oauth/token" };
    let exchange = laravel::http::client::post(format!("{base}{token_path}")).accept_json().form(json!({
        "client_id": instance.client_id, "client_secret": secret, "code": code,
        "grant_type": "authorization_code", "redirect_uri": callback_url(instance), "code_verifier": verifier,
    }));
    let (status, token) = super::outbound::send_json(exchange, base).await?;
    let access = token["access_token"].as_str().filter(|_| (200..300).contains(&status)).ok_or_else(|| {
        tracing::warn!(base, status, "a forge instance refused a sign-in's code");
        laravel::abort_with(400, format!("{base} refused the sign-in; try again"))
    })?;
    let refresh = token["refresh_token"].as_str().map(str::to_owned);
    if instance.forge == ForgeKind::Forgejo {
        let user = super::forgejo::me(base, access)
            .await
            .map_err(|e| laravel::abort_with(400, format!("{base} didn't say who signed in ({e})")))?;
        let profile = super::forgejo::profile_of(user);
        return Ok(social::User {
            provider: social::Provider::from(sign_in_name(instance)),
            id: profile.id,
            name: profile.name,
            nickname: profile.nickname,
            email: profile.email,
            avatar: profile.avatar,
            token: social::Token { access: access.to_string(), refresh, expires_at: None, scopes: Vec::new() },
            raw: profile.raw,
        });
    }
    let (status, user) = super::outbound::get_json(base, access, "/api/v4/user").await?;
    if !(200..300).contains(&status) || user["id"].as_i64().is_none() {
        return Err(laravel::abort_with(400, format!("{base} didn't say who signed in (HTTP {status})")));
    }
    // GitLab lists a person's addresses only once their account is confirmed, so the primary one counts then
    let confirmed = !user["confirmed_at"].is_null();
    Ok(social::User {
        provider: social::Provider::from(sign_in_name(instance)),
        id: user["id"].as_i64().map(|i| i.to_string()).unwrap_or_default(),
        name: user["name"].as_str().map(str::to_owned),
        nickname: user["username"].as_str().map(str::to_owned),
        email: user["email"].as_str().map(|address| social::Email { address: address.to_owned(), verified: confirmed }),
        avatar: user["avatar_url"].as_str().map(str::to_owned),
        token: social::Token { access: access.to_string(), refresh, expires_at: None, scopes: Vec::new() },
        raw: user,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_instance_urls() {
        let n = |s: &str| normalise_base(s, false, false);
        assert_eq!(n("https://GitLab.Example.com/").as_deref(), Some("https://gitlab.example.com"));
        assert_eq!(n("https://git.example.com:8443").as_deref(), Some("https://git.example.com:8443"));
        assert_eq!(n("http://git.example.com"), None, "https only");
        assert_eq!(normalise_base("http://localhost:5196", true, false).as_deref(), Some("http://localhost:5196"));
        assert_eq!(n("https://git.example.com/gitlab"), None, "no relative URL root");
        assert_eq!(n("https://user@git.example.com"), None, "no user name");
        assert_eq!(n("https://gitlab.com"), None, "gitlab.com is VisualCI's own");
        assert_eq!(n("https://eu.gitlab.com"), None);
        assert_eq!(n("https://mygitlab.com").as_deref(), Some("https://mygitlab.com"));
        assert_eq!(n("not a url"), None);
        for ip in ["https://10.0.0.5", "https://127.0.0.1:8443", "https://[::1]", "https://169.254.169.254"] {
            assert_eq!(n(ip), None, "{ip}: an address, not a name");
            assert_eq!(
                normalise_base(&ip.replace("https", "http"), true, false),
                None,
                "{ip}: not even off production"
            );
        }
        assert!(normalise_base("http://10.0.0.5:8080", true, true).is_some(), "with private addresses allowed");
    }
}
