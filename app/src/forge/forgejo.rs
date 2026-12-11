//! Forgejo, and Gitea, which shares its API (sc-8518): Codeberg, the Forgejo `VISUALCI_FORGEJO_URL` names, or one an
//! organization added (`forge::instances`). Laravel's social login runs the OAuth dance through [`Driver`]; [`sign_in`]
//! then reads the repositories the person can reach and their permission on each.
//!
//! A sign-in asks only to read (`read:user read:repository`, [`SIGN_IN_SCOPES`]), and its refresh token is the one
//! token VisualCI keeps of a person's (`forge::forgejo_access`), for the hourly recheck: Forgejo lets nobody but a
//! repository's admins read someone else's permission on it, so the bot can't. Adding a repository asks once more, for
//! `write:repository` ([`HOOK_SCOPES`]), only to add its webhook (`forge::forgejo_hooks`).
//!
//! Forgejo's API is at `/api/v1`; lists page with `limit` (Codeberg's largest is 50) and `page`.

use laravel::auth::social::{self, Email, Profile, Tokens};
use laravel::http::client;
use serde_json::{Value, json};

use super::{ForgeKind, Identity, Permission, Repository, SignIn};

/// What a sign-in asks for: who they are, their addresses, and the repositories they can reach.
pub const SIGN_IN_SCOPES: &[&str] = &["read:user", "read:repository"];

/// What adding a repository asks for, once: enough to add its webhook.
pub const HOOK_SCOPES: &[&str] = &["write:repository"];

/// Social login's provider for [`HOOK_SCOPES`]: its own OAuth application (`FORGEJO_HOOKS_CLIENT_ID`), so the grant
/// a sign-in made, whose refresh token VisualCI keeps, never widens to writing.
pub const HOOKS_PROVIDER: &str = "forgejo-hooks";

/// The `installation` of a repository VisualCI reaches through its bot.
pub const BOT: &str = "bot";

/// A list's page size: Codeberg's largest.
const PAGE: u32 = 50;

/// The most pages a list reads, so a call makes a bounded number of requests; past it the log says so.
pub const MAX_PAGES: u32 = 40;

/// What people call the Forgejo VisualCI is set up with: Codeberg, or Forgejo for any other.
#[must_use]
pub fn name() -> &'static str {
    let url =
        laravel::config().get::<crate::config::Forgejo>().map(|f| f.url.trim_end_matches('/').to_ascii_lowercase());
    if url.as_deref().is_none_or(|u| u == super::CODEBERG) { "Codeberg" } else { "Forgejo" }
}

/// Social login's `forgejo` provider (and [`HOOKS_PROVIDER`]).
pub struct Driver {
    pub url: String,
    pub scopes: &'static [&'static str],
}

impl Driver {
    fn base(&self) -> &str {
        self.url.trim_end_matches('/')
    }
}

impl social::Driver for Driver {
    fn authorize_url(&self) -> String {
        format!("{}/login/oauth/authorize", self.base())
    }

    fn token_url(&self) -> String {
        format!("{}/login/oauth/access_token", self.base())
    }

    fn scopes(&self) -> &[&str] {
        self.scopes
    }

    async fn user(&self, tokens: &Tokens<'_>) -> Result<Profile, social::Error> {
        let user = me(self.base(), tokens.access_token()).await.map_err(|e| social::Error::Provider(e.to_string()))?;
        Ok(profile_of(user))
    }
}

/// `/api/v1/user`, as the token's owner.
///
/// # Errors
/// When the server can't be reached or refuses the token.
pub async fn me(base: &str, token: &str) -> laravel::Result<Value> {
    get(base, token, "/user").await?.ok_or_else(|| laravel::Error::msg("Forgejo /user: HTTP 404"))
}

/// A social login profile from `/api/v1/user`. Its address counts as verified only through `/user/emails`
/// ([`sign_in`]).
#[must_use]
pub fn profile_of(user: Value) -> Profile {
    Profile {
        id: user["id"].as_i64().map(|i| i.to_string()).unwrap_or_default(),
        name: user["full_name"].as_str().filter(|n| !n.is_empty()).map(str::to_owned),
        nickname: user["login"].as_str().map(str::to_owned),
        email: user["email"].as_str().map(|address| Email { address: address.to_owned(), verified: false }),
        avatar: user["avatar_url"].as_str().map(str::to_owned),
        raw: user,
    }
}

/// Everything a Forgejo sign-in learns, from the profile social login fetched and the person's token.
///
/// # Errors
/// When the server can't be reached or refuses.
pub async fn sign_in(base: &str, profile: &social::User) -> laravel::Result<SignIn> {
    let base = base.trim_end_matches('/');
    let token = profile.token.access.as_str();
    let raw = &profile.raw;
    let mut addresses: Vec<(bool, String)> = list(base, token, "/user/emails")
        .await?
        .iter()
        .filter(|e| e["verified"] == true)
        .filter_map(|e| Some((e["primary"] == true, e["email"].as_str()?.to_lowercase())))
        .collect();
    addresses.sort_by_key(|(primary, _)| !primary);
    let verified_emails = addresses.into_iter().map(|(_, e)| e).fold(Vec::new(), |mut v, e| {
        if !e.is_empty() && !v.contains(&e) {
            v.push(e);
        }
        v
    });
    Ok(SignIn {
        identity: Identity {
            forge: ForgeKind::Forgejo,
            id: profile.id.clone(),
            login: raw["login"].as_str().unwrap_or_default().to_string(),
            name: profile.name.clone(),
            avatar_url: profile.avatar.clone(),
            verified_emails,
            site: site_of(base),
        },
        repositories: repositories(base, token).await?,
    })
}

/// Every repository the token's owner can reach, owned, as a collaborator or through an organization's team, with
/// their permission on each.
///
/// # Errors
/// When the server can't be reached or refuses the token.
pub async fn repositories(base: &str, token: &str) -> laravel::Result<Vec<(Repository, Permission)>> {
    Ok(repositories_listed(base, token).await?.0)
}

/// [`repositories`], and whether the list is whole (it stopped short at [`MAX_PAGES`] otherwise).
///
/// # Errors
/// When the server can't be reached or refuses the token.
pub async fn repositories_listed(base: &str, token: &str) -> laravel::Result<(Vec<(Repository, Permission)>, bool)> {
    let base = base.trim_end_matches('/');
    let mut out = Vec::new();
    let (listed, more) = pages(base, token, "/user/repos").await?.unwrap_or_default();
    if more {
        tracing::warn!(listed = listed.len(), "a Forgejo list of repositories was read only in part");
    }
    for repo in listed {
        let repository = repo["html_url"]
            .as_str()
            .and_then(Repository::parse_forgejo)
            .filter(|r| r.site_url().eq_ignore_ascii_case(base));
        if let (Some(repository), Some(permission)) = (repository, permission_of(&repo)) {
            out.push((repository.with_id(repo["id"].as_i64().map(|i| i.to_string())), permission));
        }
    }
    Ok((out, !more))
}

/// An identity's `site`: empty for Codeberg and the Forgejo this server is set up with, whose verified addresses are
/// trusted to match an account by email; the base URL for a server an organization added, whose addresses its own
/// admins can set, so they never match an account (`Identity::trusted_emails`).
#[must_use]
pub fn site_of(base: &str) -> String {
    let base = base.trim().trim_end_matches('/').to_ascii_lowercase();
    let ours = laravel::config()
        .get::<crate::config::Forgejo>()
        .is_some_and(|f| f.url.trim_end_matches('/').eq_ignore_ascii_case(&base));
    if base == super::CODEBERG || ours { String::new() } else { base }
}

/// A repository's `permissions` as a permission: admin → admin, push → write, pull → read.
#[must_use]
pub fn permission_of(repo: &Value) -> Option<Permission> {
    let p = &repo["permissions"];
    if p["admin"] == true {
        Some(Permission::Admin)
    } else if p["push"] == true {
        Some(Permission::Write)
    } else if p["pull"] == true {
        Some(Permission::Read)
    } else {
        None
    }
}

/// A repository's path in the API: `/repos/owner/name`.
fn repo_api(path: &str) -> String {
    format!("/repos/{path}")
}

/// A path segment, percent-encoded (a branch name may hold `/`).
fn segment(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// GET an API path (`/repos/...`) as JSON, through `forge::outbound`; `None` on 404.
///
/// # Errors
/// When the server can't be reached, or answers anything but success or 404.
pub(crate) async fn get(base: &str, token: &str, path: &str) -> laravel::Result<Option<Value>> {
    let base = base.trim_end_matches('/');
    let (status, body) = super::outbound::get_json(base, token, &format!("/api/v1{path}")).await?;
    if status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(laravel::Error::msg(format!("Forgejo GET {path}: HTTP {status}")));
    }
    Ok(Some(body))
}

/// The items of a paged list, up to [`MAX_PAGES`] pages; `None` on 404, and with `true` when it went on past them.
async fn pages(base: &str, token: &str, path: &str) -> laravel::Result<Option<(Vec<Value>, bool)>> {
    let sep = if path.contains('?') { '&' } else { '?' };
    let mut items = Vec::new();
    for page in 1..=MAX_PAGES {
        let Some(batch) = get(base, token, &format!("{path}{sep}limit={PAGE}&page={page}")).await? else {
            return Ok(None);
        };
        let batch = batch.as_array().cloned().unwrap_or_default();
        let done = batch.len() < PAGE as usize;
        items.extend(batch);
        if done {
            return Ok(Some((items, false)));
        }
    }
    Ok(Some((items, true)))
}

/// [`pages`], for a list that must be there; one cut short is logged.
async fn list(base: &str, token: &str, path: &str) -> laravel::Result<Vec<Value>> {
    let (items, more) = pages(base, token, path).await?.unwrap_or_default();
    if more {
        tracing::warn!(path, listed = items.len(), "a Forgejo list was read only in part");
    }
    Ok(items)
}

/// A repository (`owner/name`) as the API answers; `None` when the token can't see it.
///
/// # Errors
/// When the server can't be reached or refuses the token.
pub async fn repo(base: &str, token: &str, path: &str) -> laravel::Result<Option<Value>> {
    get(base, token, &repo_api(path)).await
}

/// What VisualCI keeps of a repository: its permanent ID, whether it's public, its default branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFacts {
    pub id: String,
    /// Neither private nor internal (visible only to the server's signed-in users).
    pub public: bool,
    pub default_branch: String,
}

/// [`RepoFacts`] from a repository's JSON.
#[must_use]
pub fn facts_of(repo: &Value) -> Option<RepoFacts> {
    Some(RepoFacts {
        id: repo["id"].as_i64()?.to_string(),
        public: repo["private"] == false && repo["internal"] != true,
        default_branch: repo["default_branch"].as_str().unwrap_or_default().to_string(),
    })
}

/// The bot's access to a repository as an installation: a collaborator with write access can post statuses and
/// comments.
///
/// # Errors
/// When the server can't be reached or refuses the bot's token.
pub async fn installation_for(base: &str, token: &str, path: &str) -> laravel::Result<Option<String>> {
    let permission = repo(base, token, path).await?.as_ref().and_then(permission_of);
    Ok(permission.filter(|p| *p >= Permission::Write).map(|_| BOT.to_string()))
}

/// How a repository gives VisualCI access: add the bot as a collaborator with write access.
#[must_use]
pub fn install_hint(base: &str, bot: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    format!(
        "add {bot} to {path} as a collaborator with Write access ({base}/{path}/settings/collaboration), then link it"
    )
}

/// Add the repository's webhook for VisualCI (`url`, `secret`), or set the secret on the hook with that URL it
/// already has. Returns the hook's ID, or the HTTP status the server refused it with (403: the token's owner isn't
/// an admin of the repository; 401: its token; 422: a setting). The rest are errors.
///
/// # Errors
/// When the server can't be reached or fails.
pub async fn ensure_hook(
    base: &str,
    token: &str,
    path: &str,
    url: &str,
    secret: &str,
) -> laravel::Result<Result<i64, u16>> {
    let base = base.trim_end_matches('/');
    let hooks = format!("/api/v1{}/hooks", repo_api(path));
    let (status, listed) =
        super::outbound::send_json(client::get(format!("{base}{hooks}?limit={PAGE}")).token(token).accept_json(), base)
            .await?;
    if matches!(status, 401 | 403 | 404) {
        return Ok(Err(status));
    }
    let existing = listed
        .as_array()
        .into_iter()
        .flatten()
        .find(|h| h["config"]["url"].as_str() == Some(url))
        .and_then(|h| h["id"].as_i64());
    // `gitea`: both Forgejo and Gitea take it, and sign it the same way (X-Gitea-Signature)
    let config = json!({ "url": url, "content_type": "json", "secret": secret });
    let events = json!(["pull_request", "delete"]);
    let request = match existing {
        Some(hook) => client::patch(format!("{base}{hooks}/{hook}"))
            .token(token)
            .json(json!({ "config": config, "events": events, "active": true })),
        None => client::post(format!("{base}{hooks}"))
            .token(token)
            .json(json!({ "type": "gitea", "config": config, "events": events, "active": true })),
    };
    let (status, made) = super::outbound::send_json(request, base).await?;
    if matches!(status, 400 | 401 | 403 | 404 | 422) {
        return Ok(Err(status));
    }
    if !(200..300).contains(&status) {
        return Err(laravel::Error::msg(format!("Forgejo {hooks}: HTTP {status}")));
    }
    existing.or_else(|| made["id"].as_i64()).map(Ok).ok_or_else(|| laravel::Error::msg("Forgejo named no hook"))
}

/// Ask the server to send the hook a test delivery, so `forgejo_webhook::receive` records that it works. A repository
/// without commits can't send one; that's only logged.
pub async fn test_hook(base: &str, token: &str, path: &str, hook: i64) {
    let base = base.trim_end_matches('/');
    let test = format!("{base}/api/v1{}/hooks/{hook}/tests", repo_api(path));
    match super::outbound::send(client::post(test).token(token), base).await {
        Ok((status, _)) if (200..300).contains(&status) => {}
        Ok((status, _)) => tracing::info!(path, status, "Forgejo sent no test delivery"),
        Err(e) => tracing::info!(path, error = %e, "Forgejo sent no test delivery"),
    }
}

/// A pull request (`number`), as the API answers; `None` on 404.
///
/// # Errors
/// When the server can't be reached or refuses the token.
pub async fn pull(base: &str, token: &str, path: &str, number: i64) -> laravel::Result<Option<Value>> {
    get(base, token, &format!("{}/pulls/{number}", repo_api(path))).await
}

/// A repository's pull requests merged and updated after `after` (RFC 3339), oldest update first. The API has no
/// "updated after" filter, so this reads closed pull requests newest update first until one is older. `None` when the
/// token can't see the repository.
///
/// # Errors
/// When the server can't be reached or refuses.
pub async fn merged_since(base: &str, token: &str, path: &str, after: &str) -> laravel::Result<Option<Vec<Value>>> {
    let api = format!("{}/pulls?state=closed&sort=recentupdate", repo_api(path));
    let mut merged = Vec::new();
    for page in 1..=MAX_PAGES {
        let Some(batch) = get(base, token, &format!("{api}&limit={PAGE}&page={page}")).await? else { return Ok(None) };
        let batch = batch.as_array().cloned().unwrap_or_default();
        let full = batch.len() == PAGE as usize;
        let mut older = false;
        for pr in batch {
            // RFC 3339 in UTC from the same server compares as text
            if pr["updated_at"].as_str().is_some_and(|u| u <= after) {
                older = true;
                break;
            }
            if pr["merged"] == true {
                merged.push(pr);
            }
        }
        if older || !full {
            break;
        }
    }
    merged.reverse();
    Ok(Some(merged))
}

/// Whether a repository, which the token can see, has a branch.
///
/// # Errors
/// When the server can't be reached or refuses.
pub async fn branch_exists(base: &str, token: &str, path: &str, branch: &str) -> laravel::Result<bool> {
    Ok(get(base, token, &format!("{}/branches/{}", repo_api(path), segment(branch))).await?.is_some())
}

/// The token's owner's permanent user ID.
///
/// # Errors
/// When the server can't be reached or refuses the token.
pub async fn user_id(base: &str, token: &str) -> laravel::Result<String> {
    me(base, token).await?["id"]
        .as_i64()
        .map(|i| i.to_string())
        .ok_or_else(|| laravel::Error::msg("Forgejo /user named no ID"))
}

/// A refresh token traded for a new access token, and the new refresh token (Forgejo issues a new one each time, and
/// the old one stops working). `Ok(None)` when the server refuses it (revoked, expired, or already used).
///
/// # Errors
/// When the server can't be reached or answers anything else.
pub async fn refresh(
    base: &str,
    client: (&str, &str),
    refresh_token: &str,
) -> laravel::Result<Option<(String, String)>> {
    let base = base.trim_end_matches('/');
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", client.0),
        ("client_secret", client.1),
    ];
    let request = client::post(format!("{base}/login/oauth/access_token")).form(form).accept_json();
    let (status, body) = super::outbound::send_json(request, base).await?;
    if matches!(status, 400 | 401) {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(laravel::Error::msg(format!("Forgejo token refresh: HTTP {status}")));
    }
    let access = body["access_token"].as_str().map(str::to_string);
    let next = body["refresh_token"].as_str().map(str::to_string);
    Ok(access.zip(next))
}
