//! The VisualCI GitHub App acting as itself (sc-8900, the forge side), ported from today's server: a JWT signed with
//! the App's private key, installation tokens, and a person's permission on a repository through an installation.
//! Its webhook is in `forge::webhooks`.

use laravel::http::client;
use serde_json::Value;

use super::Permission;

fn api() -> String {
    super::github_api()
}

/// The App (`GITHUB_APP_ID`, `GITHUB_APP_PRIVATE_KEY_BASE64`: its PEM key, base64-encoded to fit one line) and its
/// webhook's secret (`GITHUB_WEBHOOK_SECRET`). Without the secret, the webhook answers 404.
#[derive(Clone, laravel::config::Section)]
pub struct GithubApp {
    #[env("GITHUB_APP_ID")]
    pub app_id: Option<String>,
    #[env("GITHUB_APP_PRIVATE_KEY_BASE64")]
    pub private_key_base64: Option<String>,
    #[env("GITHUB_WEBHOOK_SECRET")]
    pub webhook_secret: Option<String>,
}

/// At boot: production runs only with GitHub fully configured. Sign-in needs the OAuth application
/// (`GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET`), and checks, pull request comments and the webhook need the App
/// (`GITHUB_APP_ID`, `GITHUB_APP_PRIVATE_KEY_BASE64`, `GITHUB_WEBHOOK_SECRET`). Without them the app would start
/// with no way to sign in and nothing reported to GitHub, and say so nowhere (3 Dec 2026: the cutover's manifests
/// read the wrong Secret keys, and the sign-in page offered no forge).
///
/// # Errors
/// In production, naming each setting that's missing.
pub fn check(app: &GithubApp, apps: &crate::auth::sign_in::ForgeApps, production: bool) -> laravel::Result<()> {
    if !production {
        return Ok(());
    }
    let set = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
    let missing: Vec<&str> = [
        ("GITHUB_CLIENT_ID", &apps.github),
        ("GITHUB_CLIENT_SECRET", &apps.github_secret),
        ("GITHUB_APP_ID", &app.app_id),
        ("GITHUB_APP_PRIVATE_KEY_BASE64", &app.private_key_base64),
        ("GITHUB_WEBHOOK_SECRET", &app.webhook_secret),
    ]
    .into_iter()
    .filter(|(_, v)| !set(v))
    .map(|(name, _)| name)
    .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(laravel::Error::msg(format!(
        "GitHub isn't configured: {} not set. Production needs all five: without them nobody can sign in, and no \
         check or pull request comment reaches GitHub.",
        missing.join(", ")
    )))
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
        return Err(err("the GitHub App isn't configured (GITHUB_APP_ID, GITHUB_APP_PRIVATE_KEY_BASE64)"));
    };
    let now = laravel::now().timestamp().as_second();
    let claims = AppClaims { iat: now - 60, exp: now + 540, iss: id.to_string() };
    let pem = base64::engine::general_purpose::STANDARD
        .decode(key.trim())
        .map_err(|e| err(format!("the App's private key isn't base64: {e}")))?;
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(&pem).map_err(err)?;
    jsonwebtoken::encode(&jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256), &claims, &key).map_err(err)
}

/// GET a GitHub API path as JSON; `None` on 404.
async fn get(token: &str, path: &str) -> laravel::Result<Option<Value>> {
    let response = client::get(format!("{}{path}", api()))
        .token(token)
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "visualci")
        .await?;
    if response.status() == 404 {
        return Ok(None);
    }
    if !response.successful() {
        return Err(err(format!("GET {path}: HTTP {}", response.status())));
    }
    Ok(Some(response.json()?))
}

/// A token for one of the App's installations.
///
/// # Errors
/// When the App isn't configured, or GitHub refuses its credentials.
pub async fn installation_token(app: &GithubApp, installation: &str) -> laravel::Result<String> {
    let response = client::post(format!("{}/app/installations/{installation}/access_tokens", api()))
        .token(app_jwt(app)?)
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "visualci")
        .await?;
    if !response.successful() {
        return Err(err(format!("installation token: HTTP {}", response.status())));
    }
    let body: Value = response.json()?;
    body["token"].as_str().map(str::to_string).ok_or_else(|| err("an installation token response without a token"))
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

/// A repository an installation was granted: `owner/name`, GitHub's ID for it, and whether it's archived.
pub struct Granted {
    pub full_name: String,
    pub id: Option<String>,
    pub archived: bool,
}

/// Every repository an installation was granted (with its token), up to `limit`.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn installation_repositories(token: &str, limit: usize) -> laravel::Result<Vec<Granted>> {
    let mut out = Vec::new();
    for page in 1..=50 {
        let Some(body) = get(token, &format!("/installation/repositories?per_page=100&page={page}")).await? else {
            break;
        };
        let items = body["repositories"].as_array().cloned().unwrap_or_default();
        let n = items.len();
        for r in items {
            let Some(full_name) = r["full_name"].as_str() else { continue };
            out.push(Granted {
                full_name: full_name.to_string(),
                id: r["id"].as_i64().map(|i| i.to_string()),
                archived: r["archived"].as_bool().unwrap_or(false),
            });
            if out.len() >= limit {
                return Ok(out);
            }
        }
        if n < 100 {
            break;
        }
    }
    Ok(out)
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

/// Every collaborator on a repository (`owner/name`) with their permission, keyed by GitHub user ID: direct
/// collaborators, team members and organization members with access, as `affiliation=all` lists them. Public
/// visibility gives nobody a place on it. `Err` when it can't be read completely (a partial list would drop people);
/// also when GitHub's rate limit is down to [`RATE_LIMIT_RESERVE`].
///
/// # Errors
/// Those.
pub async fn collaborators(token: &str, repo: &str) -> laravel::Result<Vec<(String, Permission)>> {
    let mut out = Vec::new();
    for page in 1..=50 {
        let response = client::get(format!("{}/repos/{repo}/collaborators", api()))
            .token(token)
            .header("accept", "application/vnd.github+json")
            .header("user-agent", "visualci")
            .query([("affiliation", "all".to_string()), ("per_page", "100".to_string()), ("page", page.to_string())])
            .await?;
        if !response.successful() {
            return Err(err(format!("GET /repos/{repo}/collaborators: HTTP {}", response.status())));
        }
        let remaining = response.header("x-ratelimit-remaining").and_then(|v| v.parse::<i64>().ok());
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
            return Ok(out);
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

/// A repository as GitHub describes it (`GET /repos/{path}`: visibility, licence, ID); `None` when the installation
/// can't see it.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn repository(token: &str, repo: &str) -> laravel::Result<Option<Value>> {
    get(token, &format!("/repos/{repo}")).await
}

/// Whether a branch exists in a repository (`None` when the installation can't see the repository).
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn branch_exists(token: &str, repo: &str, branch: &str) -> laravel::Result<Option<bool>> {
    if get(token, &format!("/repos/{repo}")).await?.is_none() {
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
    Ok(Some(get(token, &format!("/repos/{repo}/branches/{branch}")).await?.is_some()))
}

/// A repository's permanent ID, by its path (`None` when the installation can't see it).
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn repository_id(token: &str, repo: &str) -> laravel::Result<Option<String>> {
    Ok(get(token, &format!("/repos/{repo}")).await?.and_then(|v| v["id"].as_i64().map(|i| i.to_string())))
}

/// Whether an error is GitHub's rate limit running low ([`collaborators`]): the work waits for the next run.
#[must_use]
pub fn rate_limited(e: &laravel::Error) -> bool {
    e.to_string().contains("the rate limit is down")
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
        s => return Err(err(format!("GET /repos/{repo}/collaborators/{login}: HTTP {s}"))),
    }
    let Some(v) = get(&token, &format!("/repos/{repo}/collaborators/{login}/permission")).await? else {
        return Ok(None);
    };
    // `role_name` says maintain and triage, which `permission` folds into write and read
    Ok(v["role_name"].as_str().and_then(permission_from).or_else(|| v["permission"].as_str().and_then(permission_from)))
}
