//! The VisualCI GitHub App acting as itself (sc-8900, the forge side), ported from today's server: a JWT signed with
//! the App's private key, installation tokens, and a person's permission on a repository through an installation.
//! Its webhook is in `forge::webhooks`.

use laravel::http::client;
use serde_json::Value;

use super::Permission;
use crate::config::GithubApp;

fn api() -> String {
    super::github_api()
}

fn err(e: impl std::fmt::Display) -> laravel::Error {
    laravel::Error::msg(format!("GitHub: {e}"))
}

#[derive(serde::Serialize)]
struct AppClaims {
    iat: i64,
    exp: i64,
    iss: String,
}

/// A JWT that authenticates as the App itself, for nine minutes.
fn app_jwt(app: &GithubApp) -> laravel::Result<String> {
    use base64::Engine;
    let (Some(id), Some(key)) = (app.app_id.as_deref(), app.private_key_base64.as_deref()) else {
        return Err(err(
            "the GitHub App isn't configured (VISUALCI_GITHUB_APP_ID, VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64)",
        ));
    };
    let now = laravel::now().timestamp().as_second();
    let claims = AppClaims { iat: now - 60, exp: now + 540, iss: id.to_string() };
    let pem = base64::engine::general_purpose::STANDARD
        .decode(key.trim())
        .map_err(|e| err(format!("the App's private key isn't base64: {e}")))?;
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(&pem).map_err(err)?;
    jsonwebtoken::encode(&jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256), &claims, &key).map_err(err)
}

/// GET a GitHub API path as JSON; `None` on 404. A 401 forgets the installation token it was sent with, if it was one
/// ([`token_refused`]).
pub(crate) async fn get(token: &str, path: &str) -> laravel::Result<Option<Value>> {
    let response = client::get(format!("{}{path}", api()))
        .token(token)
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "visualci")
        .await?;
    if response.status() == 404 {
        return Ok(None);
    }
    if response.status() == 401 {
        token_refused(token).await;
    }
    if rate_limit_answer(&response) {
        return Err(rate_limit_error(&format!("GET {path}"), &response));
    }
    if !response.successful() {
        return Err(err(format!("GET {path}: HTTP {}", response.status())));
    }
    Ok(Some(response.json()?))
}

/// What [`rate_limited`] looks for in an error made from a rate-limit answer.
const RATE_LIMIT_ANSWER: &str = "GitHub's rate limit answered";

/// Whether GitHub's answer is its rate limit, primary or secondary: a 429, or a 403 with no calls left, a
/// `retry-after`, or a message naming a rate limit. Such an answer says nothing about access.
fn rate_limit_answer(response: &client::Response) -> bool {
    response.status() == 429
        || (response.status() == 403
            && (response.header("x-ratelimit-remaining") == Some("0")
                || response.header("retry-after").is_some()
                || response.text().to_ascii_lowercase().contains("rate limit")))
}

/// The error for a rate-limit answer, which [`rate_limited`] recognises so the sync defers instead of failing.
fn rate_limit_error(what: &str, response: &client::Response) -> laravel::Error {
    err(format!("{what}: HTTP {}, {RATE_LIMIT_ANSWER}", response.status()))
}

/// Whether a 403 says the installation can't read the resource ("Resource not accessible by integration"), and isn't
/// a rate limit. Any other 403 (no message, or another reason) isn't taken as "can't see it".
fn not_accessible(response: &client::Response) -> bool {
    response.status() == 403
        && !rate_limit_answer(response)
        && response
            .json::<Value>()
            .ok()
            .is_some_and(|body| body["message"].as_str() == Some("Resource not accessible by integration"))
}

/// How long before GitHub's expiry a cached installation token stops being used.
const TOKEN_MARGIN_SECONDS: i64 = 300;

fn token_key(installation: &str) -> String {
    format!("github:installation-token:{installation}")
}

/// The cache key naming the installation a token belongs to, by the token's SHA-256 (the token itself is never a key).
fn token_owner_key(token: &str) -> String {
    use sha2::Digest;
    format!("github:installation-token-owner:{}", hex::encode(sha2::Sha256::digest(token.as_bytes())))
}

/// A token for one of the App's installations: the cached one (encrypted with `APP_KEY` in the cache store) until five
/// minutes before GitHub's expiry, else a new one, so linking repositories, rechecks and checks don't each mint one with
/// the App's own credentials, whose rate limit every customer shares. A token GitHub didn't say the expiry of isn't
/// cached.
///
/// # Errors
/// When the App isn't configured, or GitHub refuses its credentials.
pub async fn installation_token(app: &GithubApp, installation: &str) -> laravel::Result<String> {
    let key = token_key(installation);
    match laravel::cache::get::<String>(&key).await {
        Ok(Some(sealed)) => match laravel::crypt::decrypt_string(&sealed) {
            Ok(token) => return Ok(token),
            Err(e) => tracing::warn!(installation, error = %e, "a cached installation token didn't decrypt"),
        },
        Ok(None) => {}
        Err(e) => tracing::warn!(installation, error = %e, "the cache store didn't answer for an installation token"),
    }
    let response = client::post(format!("{}/app/installations/{installation}/access_tokens", api()))
        .token(app_jwt(app)?)
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "visualci")
        .await?;
    if rate_limit_answer(&response) {
        return Err(rate_limit_error("installation token", &response));
    }
    if !response.successful() {
        return Err(err(format!("installation token: HTTP {}", response.status())));
    }
    let body: Value = response.json()?;
    let token = body["token"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| err("an installation token response without a token"))?;
    let expires = body["expires_at"].as_str().and_then(|t| t.parse::<laravel::time::Timestamp>().ok());
    if let Some(expires) = expires {
        let seconds = expires.as_second() - laravel::now().timestamp().as_second() - TOKEN_MARGIN_SECONDS;
        if seconds > 60 {
            remember_token(installation, &token, seconds).await;
        }
    }
    Ok(token)
}

async fn remember_token(installation: &str, token: &str, seconds: i64) {
    use laravel::time::ToSpan;
    let sealed = match laravel::crypt::encrypt_string(token) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(error = %e, "couldn't encrypt an installation token to cache it");
            return;
        }
    };
    let stored = async {
        laravel::cache::put(&token_key(installation), sealed, seconds.seconds()).await?;
        laravel::cache::put(&token_owner_key(token), installation.to_string(), seconds.seconds()).await
    };
    if let Err(e) = stored.await {
        tracing::warn!(installation, error = %e, "couldn't cache an installation token");
    }
}

/// GitHub answered 401 to a request with this token: if it's a cached installation token, forget it, so the next call
/// mints a new one.
pub async fn token_refused(token: &str) {
    let owner = token_owner_key(token);
    if let Ok(Some(installation)) = laravel::cache::get::<String>(&owner).await {
        let _ = laravel::cache::forget(&token_key(&installation)).await;
        let _ = laravel::cache::forget(&owner).await;
        tracing::info!(installation, "GitHub refused a cached installation token: forgotten");
    }
}

/// Whether the App's installation `id` exists (a delivery can be stale, or redelivered after the installation went).
///
/// # Errors
/// When the App isn't configured, or GitHub can't be reached or refuses.
pub async fn installation_exists(app: &GithubApp, id: &str) -> laravel::Result<bool> {
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(false);
    }
    Ok(get(&app_jwt(app)?, &format!("/app/installations/{id}")).await?.is_some())
}

/// An installation of the App as GitHub describes it (its `account`, `suspended_at`), or `None` when it's gone.
///
/// # Errors
/// When the App isn't configured, or GitHub can't be reached or refuses.
pub async fn installation(app: &GithubApp, id: &str) -> laravel::Result<Option<Value>> {
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    get(&app_jwt(app)?, &format!("/app/installations/{id}")).await
}

/// An account's display name on GitHub (an organization's or a person's `name`), else its login.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn account_name(token: &str, login: &str, account_type: &str) -> laravel::Result<String> {
    let path = if account_type == "Organization" { format!("/orgs/{login}") } else { format!("/users/{login}") };
    Ok(get(token, &path)
        .await?
        .and_then(|v| v["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string))
        .unwrap_or_else(|| login.to_string()))
}

/// A GitHub user's role in a GitHub organization (`admin` for an owner, `member`), read live with an installation's
/// token: `None` when they aren't an active member, or the App can't read the organization's members (it needs the
/// Members: read permission).
///
/// # Errors
/// When GitHub can't be reached.
pub async fn organization_role(token: &str, org: &str, user_id: &str) -> laravel::Result<Option<String>> {
    let Ok(id) = user_id.parse::<u64>() else { return Ok(None) };
    let Some(user) = get(token, &format!("/user/{id}")).await? else { return Ok(None) };
    let Some(login) = user["login"].as_str() else { return Ok(None) };
    match get(token, &format!("/orgs/{org}/memberships/{login}")).await {
        Ok(Some(m)) if m["state"] == "active" => Ok(m["role"].as_str().map(str::to_string)),
        Ok(_) => Ok(None),
        Err(e) => {
            tracing::warn!(org, error = %e, "reading an organization membership");
            Ok(None)
        }
    }
}

/// Whether a GitHub user (`login`) is an active member of a team (`org/team-slug`), read live with an installation's
/// token (the App's Members: read permission). `false` when the team doesn't exist or they aren't in it.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn team_member(token: &str, team: &str, login: &str) -> laravel::Result<bool> {
    let Some((org, slug)) = team.split_once('/') else { return Ok(false) };
    Ok(get(token, &format!("/orgs/{org}/teams/{slug}/memberships/{login}"))
        .await?
        .is_some_and(|m| m["state"] == "active"))
}

/// Whether a team (`org/team-slug`) exists and the installation can see it.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn team_exists(token: &str, team: &str) -> laravel::Result<bool> {
    let Some((org, slug)) = team.split_once('/') else { return Ok(false) };
    Ok(get(token, &format!("/orgs/{org}/teams/{slug}")).await?.is_some())
}

/// A page of the App's webhook deliveries, newest first (`GET /app/hook/deliveries`, as the App), and the cursor of the
/// next page from the `Link` header, if there is one.
///
/// # Errors
/// When the App isn't configured, or GitHub refuses.
pub async fn hook_deliveries(app: &GithubApp, cursor: Option<&str>) -> laravel::Result<(Vec<Value>, Option<String>)> {
    let mut query = vec![("per_page", "100".to_string())];
    if let Some(cursor) = cursor {
        query.push(("cursor", cursor.to_string()));
    }
    let response = client::get(format!("{}/app/hook/deliveries", api()))
        .token(app_jwt(app)?)
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "visualci")
        .query(query)
        .await?;
    if !response.successful() {
        return Err(err(format!("GET /app/hook/deliveries: HTTP {}", response.status())));
    }
    let next = response.header("link").and_then(next_cursor);
    Ok((response.json()?, next))
}

/// The `cursor` of a `Link` header's `rel="next"` URL.
#[must_use]
pub fn next_cursor(link: &str) -> Option<String> {
    link.split(',').find(|part| part.contains("rel=\"next\"")).and_then(|part| {
        let url = part.split(';').next()?.trim().trim_start_matches('<').trim_end_matches('>');
        let query = url.split_once('?')?.1;
        url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "cursor").map(|(_, v)| v.into_owned())
    })
}

/// Ask GitHub to deliver a webhook delivery again (`POST /app/hook/deliveries/{id}/attempts`, as the App).
///
/// # Errors
/// When the App isn't configured, or GitHub refuses.
pub async fn redeliver(app: &GithubApp, delivery_id: i64) -> laravel::Result<()> {
    let response = client::post(format!("{}/app/hook/deliveries/{delivery_id}/attempts", api()))
        .token(app_jwt(app)?)
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "visualci")
        .await?;
    if !response.successful() {
        return Err(err(format!("redelivering {delivery_id}: HTTP {}", response.status())));
    }
    Ok(())
}

/// Where people install the App on their repositories.
#[must_use]
pub fn install_url() -> String {
    format!("{}/apps/visualci-com/installations/new", super::github_web())
}

/// The App's installation that reaches a repository (`owner/name`), if it's installed there.
///
/// # Errors
/// When the App isn't configured, or GitHub can't be reached or refuses.
pub async fn installation_for(app: &GithubApp, repo: &str) -> laravel::Result<Option<String>> {
    Ok(get(&app_jwt(app)?, &format!("/repos/{repo}/installation"))
        .await?
        .and_then(|v| v["id"].as_i64())
        .map(|i| i.to_string()))
}

/// Whether the App is configured (its ID and private key).
#[must_use]
pub fn configured(app: &GithubApp) -> bool {
    app.app_id.is_some() && app.private_key_base64.is_some()
}

/// Below this many API calls left in the hour, a recheck stops instead of using up what webhooks and checks need.
pub const RATE_LIMIT_RESERVE: i64 = 500;

/// Where GitHub's API serves a repository: `/repositories/{id}` by its permanent ID when it's known, else
/// `/repos/{owner}/{name}`. A renamed or transferred repository, or one whose organization was renamed, keeps its ID,
/// and GitHub answers its old name with a 301. This module's client follows redirects (its reads would survive one),
/// but checks and PR comments go through the `outbound` client, which refuses them, so those writes to a stale name
/// fail. The ID never goes stale. (5 Dec 2026: the
/// `visualci-com` organization became `visualcihq`.)
#[must_use]
pub fn repo_api(id: Option<&str>, path: &str) -> String {
    match numeric(id) {
        Some(id) => format!("/repositories/{id}"),
        None => format!("/repos/{path}"),
    }
}

/// A linked project's repository at [`repo_api`], from its stored ID and URL (`None` with neither).
#[must_use]
pub fn linked_repo_api(id: Option<&str>, url: Option<&str>) -> Option<String> {
    match numeric(id) {
        Some(id) => Some(format!("/repositories/{id}")),
        None => url.and_then(super::Repository::parse).map(|r| format!("/repos/{}", r.path)),
    }
}

/// A GitHub ID: digits only.
fn numeric(id: Option<&str>) -> Option<&str> {
    id.filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// Every collaborator on a repository (at [`repo_api`]) with their permission, keyed by GitHub user ID: direct
/// collaborators, team members and organization members with access, as `affiliation=all` lists them. Public
/// visibility gives nobody a place on it. `None` when GitHub answers 404, or 403 "Resource not accessible by
/// integration": the installation can't read it (a public repository transferred to an account the installation
/// doesn't cover still answers `GET /repositories/{id}`, but not this), so the caller treats the repository as unseen.
/// `Err` when it can't be read completely (a partial list would drop people); also when GitHub's rate limit is down to
/// [`RATE_LIMIT_RESERVE`] or answers instead (a 429, or a primary or secondary limit's 403), which [`rate_limited`]
/// recognises, and on any other 403.
///
/// # Errors
/// Those.
pub async fn collaborators(token: &str, repo: &str) -> laravel::Result<Option<Vec<(String, Permission)>>> {
    let mut out = Vec::new();
    for page in 1..=50 {
        let response = client::get(format!("{}{repo}/collaborators", api()))
            .token(token)
            .header("accept", "application/vnd.github+json")
            .header("user-agent", "visualci")
            .query([("affiliation", "all".to_string()), ("per_page", "100".to_string()), ("page", page.to_string())])
            .await?;
        if response.status() == 401 {
            token_refused(token).await;
        }
        let remaining = response.header("x-ratelimit-remaining").and_then(|v| v.parse::<i64>().ok());
        // Not readable by this installation: only a 404, or a 403 that says so. A rate limit (403 or 429, primary or
        // secondary) or any other 403 is an error, so the sync defers or fails instead of unlinking anyone
        if response.status() == 404 || not_accessible(&response) {
            return Ok(None);
        }
        if rate_limit_answer(&response) {
            return Err(rate_limit_error(&format!("GET {repo}/collaborators"), &response));
        }
        if !response.successful() {
            return Err(err(format!("GET {repo}/collaborators: HTTP {}", response.status())));
        }
        let list: Vec<Value> = response.json()?;
        let done = list.len() < 100;
        for c in &list {
            let (Some(id), Some(permission)) = (
                c["id"].as_i64(),
                c["role_name"].as_str().and_then(permission_from).or_else(|| permission_from_flags(&c["permissions"])),
            ) else {
                continue;
            };
            out.push((id.to_string(), permission));
        }
        if remaining.is_some_and(|r| r < RATE_LIMIT_RESERVE) {
            return Err(err(format!("the rate limit is down to {} calls", remaining.unwrap_or(0))));
        }
        if done {
            return Ok(Some(out));
        }
    }
    Err(err(format!("{repo} has more than 5,000 collaborators")))
}

/// The highest permission in a `permissions` object (`{admin, maintain, push, triage, pull}`).
fn permission_from_flags(flags: &Value) -> Option<Permission> {
    [
        ("admin", Permission::Admin),
        ("maintain", Permission::Maintain),
        ("push", Permission::Write),
        ("triage", Permission::Triage),
        ("pull", Permission::Read),
    ]
    .into_iter()
    .find(|(flag, _)| flags[*flag] == true)
    .map(|(_, p)| p)
}

/// A repository's `owner/name` now, by its permanent ID (`None` when the installation can't see it).
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn repository_path(token: &str, id: &str) -> laravel::Result<Option<String>> {
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(None);
    }
    Ok(get(token, &format!("/repositories/{id}")).await?.and_then(|v| v["full_name"].as_str().map(str::to_string)))
}

/// A repository (at [`repo_api`]) as GitHub describes it: its name now, visibility, licence and ID; `None` when the
/// installation can't see it.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn repository(token: &str, repo: &str) -> laravel::Result<Option<Value>> {
    get(token, repo).await
}

/// A repository's licence file as GitHub finds it (`GET {repo}/license`, the repository at [`repo_api`]): its path and
/// text. `None` when it has none GitHub found. GitHub returns the file even when it can't name the licence
/// (`NOASSERTION`).
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn licence_file(token: &str, repo: &str) -> laravel::Result<Option<(String, String)>> {
    use base64::Engine;
    let Some(answer) = get(token, &format!("{repo}/license")).await? else { return Ok(None) };
    let (Some(path), Some(content)) = (answer["path"].as_str(), answer["content"].as_str()) else { return Ok(None) };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content.split_whitespace().collect::<String>())
        .map_err(|e| err(format!("GET {repo}/license: {e}")))?;
    Ok(Some((path.to_string(), String::from_utf8_lossy(&bytes).into_owned())))
}

/// The other files in a repository's root that may be a licence's text ([`super::gnu_notice::may_be_licence`]), at
/// most six of up to 200 KB each (those named like a GNU licence first), without `except` (the licence file GitHub found): a GNU notice's licence text.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn root_licence_files(
    token: &str,
    repo: &str,
    except: &str,
) -> laravel::Result<Vec<super::open_source::LicenceFile>> {
    use base64::Engine;
    let Some(Value::Array(root)) = get(token, &format!("{repo}/contents")).await? else { return Ok(Vec::new()) };
    let mut names: Vec<String> = root
        .iter()
        .filter(|f| f["type"] == "file" && f["size"].as_u64().is_some_and(|s| s <= 200_000))
        .filter_map(|f| f["name"].as_str())
        .filter(|n| *n != except && super::gnu_notice::may_be_licence(n))
        .map(str::to_string)
        .collect();
    // Names that look like a GNU licence's text first (LICENSE-LGPL-2.1.txt, COPYING), then the rest.
    names.sort_by_key(|n| {
        let n = n.to_lowercase();
        !(n.contains("gpl") || n.starts_with("copying"))
    });
    names.truncate(6);
    let mut files = Vec::new();
    for name in names {
        let path: String = name
            .bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect();
        let Some(answer) = get(token, &format!("{repo}/contents/{path}")).await? else { continue };
        let Some(content) = answer["content"].as_str() else { continue };
        let Ok(bytes) =
            base64::engine::general_purpose::STANDARD.decode(content.split_whitespace().collect::<String>())
        else {
            continue;
        };
        files.push(super::open_source::LicenceFile { path: name, text: String::from_utf8_lossy(&bytes).into_owned() });
    }
    Ok(files)
}

/// Whether a branch exists in a repository (at [`repo_api`]; `None` when the installation can't see the repository).
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn branch_exists(token: &str, repo: &str, branch: &str) -> laravel::Result<Option<bool>> {
    if get(token, repo).await?.is_none() {
        return Ok(None);
    }
    let branch: String = branch
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    Ok(Some(get(token, &format!("{repo}/branches/{branch}")).await?.is_some()))
}

/// A repository's permanent ID, by its path (`None` when the installation can't see it).
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn repository_id(token: &str, repo: &str) -> laravel::Result<Option<String>> {
    Ok(get(token, &format!("/repos/{repo}")).await?.and_then(|v| v["id"].as_i64().map(|i| i.to_string())))
}

/// Whether an error is GitHub's rate limit running low ([`collaborators`]) or answering instead of the API (a 429, or
/// a primary or secondary limit's 403): the work waits for the next run.
#[must_use]
pub fn rate_limited(e: &laravel::Error) -> bool {
    let e = e.to_string();
    e.contains("the rate limit is down") || e.contains(RATE_LIMIT_ANSWER)
}

/// GitHub's role name for a collaborator (`admin`, `maintain`, `write`, `triage`, `read`).
fn permission_from(role: &str) -> Option<Permission> {
    match role {
        "admin" => Some(Permission::Admin),
        "maintain" => Some(Permission::Maintain),
        "write" | "push" => Some(Permission::Write),
        "triage" => Some(Permission::Triage),
        "read" | "pull" => Some(Permission::Read),
        _ => None,
    }
}

/// A person's permission on a repository (`owner/name`) through an installation (organization base permission,
/// teams and direct access all count), from their permanent GitHub ID. Only for collaborators: on a public repository
/// GitHub answers `read` for anyone, which would make every GitHub user a member of every organization linking one.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn permission(
    app: &GithubApp,
    repo: &str,
    installation: &str,
    user_id: &str,
) -> laravel::Result<Option<Permission>> {
    let token = installation_token(app, installation).await?;
    // The account's login now, from its permanent ID: a stored login may have been renamed and taken.
    let Ok(id) = user_id.parse::<u64>() else { return Ok(None) };
    let Some(user) = get(&token, &format!("/user/{id}")).await? else { return Ok(None) };
    let Some(login) = user["login"].as_str() else { return Ok(None) };
    // 204 when they're a collaborator (directly, through a team, or by the organization's base permission), 404 not
    let collaborator = client::get(format!("{}/repos/{repo}/collaborators/{login}", api()))
        .token(&token)
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "visualci")
        .await?;
    match collaborator.status().as_u16() {
        204 | 200 => {}
        404 => return Ok(None),
        401 => {
            token_refused(&token).await;
            return Err(err(format!("GET /repos/{repo}/collaborators/{login}: HTTP 401")));
        }
        s => return Err(err(format!("GET /repos/{repo}/collaborators/{login}: HTTP {s}"))),
    }
    let Some(v) = get(&token, &format!("/repos/{repo}/collaborators/{login}/permission")).await? else {
        return Ok(None);
    };
    // `role_name` says maintain and triage, which `permission` folds into write and read
    Ok(v["role_name"].as_str().and_then(permission_from).or_else(|| v["permission"].as_str().and_then(permission_from)))
}
