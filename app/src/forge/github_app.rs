//! The VisualCI GitHub App acting as itself (sc-8900, the forge side), ported from today's server: a JWT signed with
//! the App's private key, installation tokens, and a person's permission on a repository through an installation.
//! Its webhook is in `forge::webhooks`.

use laravel::http::client;
use serde_json::Value;

use super::Permission;

const API: &str = "https://api.github.com";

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
    let response = client::get(format!("{API}{path}"))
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
    let response = client::post(format!("{API}/app/installations/{installation}/access_tokens"))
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
    let collaborator = client::get(format!("{API}/repos/{repo}/collaborators/{login}"))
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
