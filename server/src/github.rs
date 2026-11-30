//! GitHub: the app's check runs on pull requests, and OAuth sign-in.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::settings::GithubSettings;

const API: &str = "https://api.github.com";
const USER_AGENT: &str = "visualci";

fn http() -> reqwest::Client {
    reqwest::Client::builder().user_agent(USER_AGENT).build().unwrap_or_default()
}

fn err(e: impl std::fmt::Display) -> Error {
    Error::string(&format!("GitHub: {e}"))
}

#[derive(Serialize)]
struct AppClaims {
    iat: i64,
    exp: i64,
    iss: String,
}

/// An installation token for the app's installation on a repository's account.
///
/// # Errors
/// When GitHub refuses the app's credentials.
pub async fn installation_token(settings: &GithubSettings, installation_id: i64) -> Result<String> {
    let now = chrono::Utc::now().timestamp();
    let claims = AppClaims { iat: now - 60, exp: now + 540, iss: settings.app_id.clone() };
    let pem = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, settings.private_key_base64.trim())
        .map_err(|e| err(format!("GitHub App private key isn't base64: {e}")))?;
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(&pem).map_err(err)?;
    let jwt =
        jsonwebtoken::encode(&jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256), &claims, &key).map_err(err)?;
    #[derive(Deserialize)]
    struct Token {
        token: String,
    }
    let response = http()
        .post(format!("{API}/app/installations/{installation_id}/access_tokens"))
        .bearer_auth(jwt)
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(err)?;
    if !response.status().is_success() {
        return Err(err(format!("installation token: HTTP {}", response.status())));
    }
    Ok(response.json::<Token>().await.map_err(err)?.token)
}

#[derive(Debug, Serialize)]
pub struct CheckRun {
    pub name: String,
    pub head_sha: String,
    /// `queued`, `in_progress` or `completed`.
    pub status: String,
    /// With `completed`: `success`, `failure`, `neutral` or `action_required`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conclusion: Option<String>,
    pub details_url: String,
    pub output: CheckOutput,
}

#[derive(Debug, Serialize)]
pub struct CheckOutput {
    pub title: String,
    pub summary: String,
}

/// Create a check run, or update it when `existing_id` is set. Returns its id.
///
/// # Errors
/// When GitHub refuses the request.
pub async fn upsert_check_run(token: &str, repo: &str, existing_id: Option<i64>, check: &CheckRun) -> Result<i64> {
    let request = match existing_id {
        Some(id) => http().patch(format!("{API}/repos/{repo}/check-runs/{id}")),
        None => http().post(format!("{API}/repos/{repo}/check-runs")),
    };
    let response = request
        .bearer_auth(token)
        .header("accept", "application/vnd.github+json")
        .json(check)
        .send()
        .await
        .map_err(err)?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(err(format!("check run: HTTP {status}: {}", body.chars().take(300).collect::<String>())));
    }
    #[derive(Deserialize)]
    struct Created {
        id: i64,
    }
    Ok(response.json::<Created>().await.map_err(err)?.id)
}

/// The URL that starts GitHub sign-in.
pub fn authorize_url(settings: &GithubSettings, redirect_uri: &str, state: &str) -> String {
    let mut url = url::Url::parse("https://github.com/login/oauth/authorize").expect("static URL");
    url.query_pairs_mut()
        .append_pair("client_id", &settings.client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state);
    url.to_string()
}

#[derive(Debug, Deserialize)]
pub struct GithubUser {
    pub id: i64,
    pub login: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    /// Every verified address on the account, primary first (from `/user/emails`), so a sign-in finds the account
    /// that was created for any of them.
    #[serde(skip)]
    pub verified_emails: Vec<String>,
}

/// Exchange an OAuth code for the signed-in user.
///
/// # Errors
/// When the code is invalid or GitHub can't be reached.
pub async fn user_from_code(settings: &GithubSettings, code: &str) -> Result<GithubUser> {
    #[derive(Deserialize)]
    struct TokenResponse {
        access_token: Option<String>,
        error: Option<String>,
    }
    let token: TokenResponse = http()
        .post("https://github.com/login/oauth/access_token")
        .header("accept", "application/json")
        .form(&[
            ("client_id", settings.client_id.as_str()),
            ("client_secret", settings.client_secret.as_str()),
            ("code", code),
        ])
        .send()
        .await
        .map_err(err)?
        .json()
        .await
        .map_err(err)?;
    let access_token =
        token.access_token.ok_or_else(|| err(token.error.unwrap_or_else(|| "no access token".into())))?;
    let mut user: GithubUser = http()
        .get(format!("{API}/user"))
        .bearer_auth(&access_token)
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(err)?
        .json()
        .await
        .map_err(err)?;
    #[derive(Deserialize)]
    struct Email {
        email: String,
        primary: bool,
        verified: bool,
    }
    let mut emails: Vec<Email> = http()
        .get(format!("{API}/user/emails"))
        .bearer_auth(&access_token)
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(err)?
        .json()
        .await
        .unwrap_or_default();
    emails.retain(|e| e.verified);
    emails.sort_by_key(|e| !e.primary);
    if user.email.is_none() {
        user.email = emails.iter().find(|e| e.primary).map(|e| e.email.clone());
    }
    user.verified_emails = emails.into_iter().map(|e| e.email.to_lowercase()).collect();
    Ok(user)
}
