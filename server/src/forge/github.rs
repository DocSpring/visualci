//! GitHub, through the VisualCI GitHub App: sign-in with the App's OAuth (user-to-server tokens), repository
//! permission and check runs through the App's installations, and the App's webhook.
//!
//! The App needs Checks and Pull requests (write: its PR comment), Metadata and Email addresses (read) on repositories
//! and Members (read)
//! on organizations, and subscribes to `pull_request`, `member`, `membership`, `organization` and `team`.

use hmac::{Hmac, Mac};
use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;

use super::{Check, ForgeEvent, ForgeKind, Identity, Permission, Repository, SignIn};
use crate::settings::GithubSettings;

const API: &str = "https://api.github.com";
const USER_AGENT: &str = "visualci";
pub const INSTALL_URL: &str = "https://github.com/apps/visualci-com/installations/new";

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

/// A JWT that authenticates as the App itself.
fn app_jwt(settings: &GithubSettings) -> Result<String> {
    let now = chrono::Utc::now().timestamp();
    let claims = AppClaims { iat: now - 60, exp: now + 540, iss: settings.app_id.clone() };
    let pem = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, settings.private_key_base64.trim())
        .map_err(|e| err(format!("GitHub App private key isn't base64: {e}")))?;
    let key = jsonwebtoken::EncodingKey::from_rsa_pem(&pem).map_err(err)?;
    jsonwebtoken::encode(&jsonwebtoken::Header::new(jsonwebtoken::Algorithm::RS256), &claims, &key).map_err(err)
}

/// GET a GitHub API path as JSON; `None` on 404.
async fn get(token: &str, path: &str) -> Result<Option<Value>> {
    let response = http()
        .get(format!("{API}{path}"))
        .bearer_auth(token)
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(err)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(err(format!("GET {path}: HTTP {}", response.status())));
    }
    Ok(Some(response.json().await.map_err(err)?))
}

/// An installation token for one of the App's installations.
///
/// # Errors
/// When GitHub refuses the App's credentials.
pub async fn installation_token(settings: &GithubSettings, installation: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Token {
        token: String,
    }
    let response = http()
        .post(format!("{API}/app/installations/{installation}/access_tokens"))
        .bearer_auth(app_jwt(settings)?)
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(err)?;
    if !response.status().is_success() {
        return Err(err(format!("installation token: HTTP {}", response.status())));
    }
    Ok(response.json::<Token>().await.map_err(err)?.token)
}

/// The App's installation on a repository (`owner/name`), if any.
///
/// # Errors
/// When GitHub refuses the App's credentials.
pub async fn installation_for(settings: &GithubSettings, repo: &str) -> Result<Option<String>> {
    Ok(get(&app_jwt(settings)?, &format!("/repos/{repo}/installation"))
        .await?
        .and_then(|v| v["id"].as_i64())
        .map(|id| id.to_string()))
}

/// Whether a repository is public and the SPDX id of the licence GitHub detected (`MIT`, `Apache-2.0`; `NOASSERTION`
/// for a licence GitHub can't name). `None` when the installation can't see the repository.
///
/// # Errors
/// When GitHub can't be reached or refuses the App's credentials.
pub async fn visibility(
    settings: &GithubSettings,
    repo: &str,
    installation: &str,
) -> Result<Option<crate::forge::Visibility>> {
    let token = installation_token(settings, installation).await?;
    Ok(get(&token, &format!("/repos/{repo}")).await?.map(|v| crate::forge::Visibility {
        id: v["id"].as_i64().map(|i| i.to_string()),
        public: v["private"] == false && v["visibility"].as_str().is_none_or(|s| s == "public"),
        licence: v["license"]["spdx_id"].as_str().map(str::to_string),
    }))
}

/// Whether a branch exists in a repository (`None` when the repository can't be seen). Needs only the Metadata
/// permission.
///
/// # Errors
/// When GitHub can't be reached or refuses the app's credentials.
pub async fn branch_exists(
    settings: &GithubSettings,
    repo: &str,
    installation: &str,
    branch: &str,
) -> Result<Option<bool>> {
    let token = installation_token(settings, installation).await?;
    if get(&token, &format!("/repos/{repo}")).await?.is_none() {
        return Ok(None);
    }
    let branch: String = url::form_urlencoded::byte_serialize(branch.as_bytes()).collect();
    Ok(Some(get(&token, &format!("/repos/{repo}/branches/{branch}")).await?.is_some()))
}

/// GitHub's role name for a collaborator (`admin`, `maintain`, `write`, `triage`, `read`, or a custom role's base).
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

/// The highest permission in a repository's `permissions` object (`{admin, maintain, push, triage, pull}`).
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

/// A person's permission on a repository through an installation (organization base permission, teams and direct
/// access all count). Only for collaborators: on a public repository GitHub answers `read` for anyone at all, which
/// would make every GitHub user a member of every organization that links one.
///
/// # Errors
/// When GitHub can't be reached.
pub async fn permission(
    settings: &GithubSettings,
    repo: &str,
    installation: &str,
    user_id: &str,
) -> Result<Option<Permission>> {
    let token = installation_token(settings, installation).await?;
    // The account's login now, from its permanent ID (`/user/{id}`): a stored login may have been renamed and taken.
    let Ok(id) = user_id.parse::<u64>() else { return Ok(None) };
    let Some(user) = get(&token, &format!("/user/{id}")).await? else { return Ok(None) };
    let Some(login) = user["login"].as_str() else { return Ok(None) };
    if !is_collaborator(&token, repo, login).await? {
        return Ok(None);
    }
    let Some(v) = get(&token, &format!("/repos/{repo}/collaborators/{login}/permission")).await? else {
        return Ok(None);
    };
    // `role_name` says maintain and triage, which `permission` folds into write and read.
    Ok(v["role_name"].as_str().and_then(permission_from).or_else(|| v["permission"].as_str().and_then(permission_from)))
}

/// Whether `login` is a collaborator on the repository (directly, through a team, or as an organization member with
/// a base permission): 204 yes, 404 no.
async fn is_collaborator(token: &str, repo: &str, login: &str) -> Result<bool> {
    let response = http()
        .get(format!("{API}/repos/{repo}/collaborators/{login}"))
        .bearer_auth(token)
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(err)?;
    match response.status() {
        s if s.is_success() => Ok(true),
        reqwest::StatusCode::NOT_FOUND => Ok(false),
        s => Err(err(format!("GET /repos/{repo}/collaborators/{login}: HTTP {s}"))),
    }
}

/// The URL that starts GitHub sign-in.
#[must_use]
pub fn authorize_url(settings: &GithubSettings, redirect_uri: &str, state: &str) -> String {
    let mut url = url::Url::parse("https://github.com/login/oauth/authorize").expect("static URL");
    url.query_pairs_mut()
        .append_pair("client_id", &settings.client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state);
    url.to_string()
}

/// Every page of a list GitHub returns under `key`.
async fn all_pages(token: &str, path: &str, key: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    for page in 1..=20 {
        let sep = if path.contains('?') { '&' } else { '?' };
        let Some(v) = get(token, &format!("{path}{sep}per_page=100&page={page}")).await? else { break };
        let batch = v[key].as_array().cloned().unwrap_or_default();
        let done = batch.len() < 100;
        items.extend(batch);
        if done {
            break;
        }
    }
    Ok(items)
}

/// Exchange an OAuth code for the person, their verified emails, and every repository of the App's installations
/// they can reach with their permission on it.
///
/// # Errors
/// When the code is invalid or GitHub can't be reached.
pub async fn sign_in(settings: &GithubSettings, code: &str) -> Result<SignIn> {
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
    let token = token.access_token.ok_or_else(|| err(token.error.unwrap_or_else(|| "no access token".into())))?;
    let user = get(&token, "/user").await?.ok_or_else(|| err("no user"))?;
    let id = user["id"].as_i64().ok_or_else(|| err("a user without an id"))?;
    #[derive(Deserialize)]
    struct Email {
        email: String,
        primary: bool,
        verified: bool,
    }
    let mut emails: Vec<Email> = get(&token, "/user/emails")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    emails.retain(|e| e.verified);
    emails.sort_by_key(|e| !e.primary);
    let mut repositories = Vec::new();
    for installation in all_pages(&token, "/user/installations", "installations").await? {
        let Some(installation) = installation["id"].as_i64() else { continue };
        let path = format!("/user/installations/{installation}/repositories");
        for repo in all_pages(&token, &path, "repositories").await? {
            let (Some(name), Some(permission)) =
                (repo["full_name"].as_str().and_then(Repository::parse), permission_from_flags(&repo["permissions"]))
            else {
                continue;
            };
            repositories.push((name, permission));
        }
    }
    Ok(SignIn {
        identity: Identity {
            forge: ForgeKind::Github,
            id: id.to_string(),
            login: user["login"].as_str().unwrap_or_default().to_string(),
            name: user["name"].as_str().map(str::to_string),
            avatar_url: user["avatar_url"].as_str().map(str::to_string),
            verified_emails: emails.into_iter().map(|e| e.email.to_lowercase()).collect(),
            site: String::new(),
        },
        repositories,
    })
}

/// `sha256=<hex hmac of the body>`, compared in constant time.
fn signed(secret: &str, header: &str, body: &[u8]) -> bool {
    let Some(hex_sig) = header.strip_prefix("sha256=") else { return false };
    let Ok(sig) = hex::decode(hex_sig) else { return false };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else { return false };
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

fn repositories(list: &Value) -> Vec<Repository> {
    list.as_array()
        .map(|l| {
            l.iter()
                .filter_map(|r| {
                    let id = r["id"].as_i64().map(|i| i.to_string());
                    r["full_name"].as_str().and_then(Repository::parse).map(|repo| repo.with_id(id))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Verify (`X-Hub-Signature-256`) and read a delivery of the App's webhook. `Ok(None)` without a webhook secret.
///
/// # Errors
/// `Unauthorized` for a bad signature, `BadRequest` for an unreadable body.
pub fn parse_webhook(
    settings: &GithubSettings,
    headers: &axum::http::HeaderMap,
    body: &[u8],
) -> Result<Option<ForgeEvent>> {
    let Some(secret) = settings.webhook_secret.as_deref() else { return Ok(None) };
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    if !signed(secret, &header("x-hub-signature-256"), body) {
        return Err(Error::Unauthorized("bad signature".into()));
    }
    let event: Value = serde_json::from_slice(body).map_err(|e| Error::BadRequest(e.to_string()))?;
    Ok(Some(read_event(&header("x-github-event"), &event)?))
}

/// One delivery as a [`ForgeEvent`].
///
/// # Errors
/// `BadRequest` for a merged pull request without its branches or merge commit.
/// The repository an event names, with GitHub's ID for it (which survives a rename).
fn repository(event: &Value) -> Option<Repository> {
    event["repository"]["full_name"]
        .as_str()
        .and_then(Repository::parse)
        .map(|r| r.with_id(event["repository"]["id"].as_i64().map(|i| i.to_string())))
}

/// A pull request event's branch: a fork's goes by its head label (`octocat:main`), as the CLI names it, so a fork's
/// `main` isn't taken for the base repository's.
fn pr_branch(event: &Value) -> Option<&str> {
    let pr = &event["pull_request"];
    let head_repo = pr["head"]["repo"]["full_name"].as_str();
    let from_fork = head_repo.is_some() && head_repo != event["repository"]["full_name"].as_str();
    if from_fork { pr["head"]["label"].as_str() } else { pr["head"]["ref"].as_str() }
}

fn deleted_branch(event: &Value, branch: Option<&str>) -> ForgeEvent {
    match (repository(event), branch) {
        (Some(repository), Some(branch)) => {
            ForgeEvent::Closed { repository, branch: branch.to_string(), why: "branch_deleted" }
        }
        _ => ForgeEvent::Ignored,
    }
}

pub fn read_event(kind: &str, event: &Value) -> Result<ForgeEvent> {
    let action = event["action"].as_str().unwrap_or_default();
    let installation = event["installation"]["id"].as_i64().map(|i| i.to_string());
    let person = |v: &Value| v["id"].as_i64().map(|i| vec![i.to_string()]).unwrap_or_default();
    Ok(match (kind, action) {
        ("pull_request", "closed") if event["pull_request"]["merged"] == true => {
            let pr = &event["pull_request"];
            let (Some(repository), Some(head), Some(base), Some(merge)) = (
                repository(event),
                pr_branch(event),
                pr["base"]["ref"].as_str(),
                pr["merge_commit_sha"].as_str(),
            ) else {
                return Err(Error::BadRequest("a merged pull request without its branches or merge commit".into()));
            };
            ForgeEvent::Merged {
                repository,
                head: head.to_string(),
                base: base.to_string(),
                merge_commit: merge.to_string(),
            }
        }
        ("pull_request", "closed" | "reopened") => {
            match (repository(event), pr_branch(event)) {
                (Some(repository), Some(branch)) if action == "closed" => {
                    ForgeEvent::Closed { repository, branch: branch.to_string(), why: "pull_request" }
                }
                (Some(repository), Some(branch)) => ForgeEvent::Reopened { repository, branch: branch.to_string() },
                _ => ForgeEvent::Ignored,
            }
        }
        // A branch deleted: GitHub sends `delete` (ref_type branch) and a `push` with `deleted: true`.
        ("delete", _) if event["ref_type"] == "branch" => deleted_branch(event, event["ref"].as_str()),
        ("push", _) if event["deleted"] == true => {
            deleted_branch(event, event["ref"].as_str().and_then(|r| r.strip_prefix("refs/heads/")))
        }
        ("installation", "created" | "unsuspend") => ForgeEvent::Installation {
            installation,
            previous: None,
            repositories: repositories(&event["repositories"]),
        },
        ("installation", "deleted" | "suspend") => ForgeEvent::Installation {
            installation: None,
            previous: installation,
            repositories: repositories(&event["repositories"]),
        },
        ("installation_repositories", "added") => ForgeEvent::Installation {
            installation,
            previous: None,
            repositories: repositories(&event["repositories_added"]),
        },
        ("installation_repositories", "removed") => ForgeEvent::Installation {
            installation: None,
            previous: installation,
            repositories: repositories(&event["repositories_removed"]),
        },
        // Made public or private, or edited: projects linked to it follow at once.
        ("repository", "publicized" | "privatized" | "edited") => {
            match event["repository"]["full_name"].as_str().and_then(Repository::parse) {
                Some(repository) => ForgeEvent::RepositoryChanged { repository, private: action == "privatized" },
                None => ForgeEvent::Ignored,
            }
        }
        // A repository collaborator added, removed or changed.
        ("member", _) => ForgeEvent::Access { people: person(&event["member"]) },
        // Someone joined or left a team.
        ("membership", _) => ForgeEvent::Access { people: person(&event["member"]) },
        // Someone joined or left the organization, or their organization role changed.
        ("organization", "member_added" | "member_removed") => {
            ForgeEvent::Access { people: person(&event["membership"]["user"]) }
        }
        // A team's repositories or permission changed, or it was deleted: anyone in it may have gained or lost access.
        ("team", "added_to_repository" | "removed_from_repository" | "edited" | "deleted") => match installation {
            Some(installation) => ForgeEvent::AccessAll { installation },
            None => ForgeEvent::Ignored,
        },
        _ => ForgeEvent::Ignored,
    })
}

#[derive(Debug, Serialize)]
struct CheckRunBody<'a> {
    name: &'a str,
    head_sha: &'a str,
    status: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    conclusion: Option<&'a str>,
    details_url: &'a str,
    output: CheckOutput<'a>,
}

#[derive(Debug, Serialize)]
struct CheckOutput<'a> {
    title: &'a str,
    summary: &'a str,
}

/// Create a check run, or update the existing one. Returns its id.
///
/// # Errors
/// When GitHub refuses the request.
pub async fn report_check(
    settings: &GithubSettings,
    repo: &str,
    installation: &str,
    existing: Option<&str>,
    check: &Check,
) -> Result<String> {
    let token = installation_token(settings, installation).await?;
    let body = CheckRunBody {
        name: &check.name,
        head_sha: &check.head_sha,
        status: &check.status,
        conclusion: check.conclusion.as_deref(),
        details_url: &check.details_url,
        output: CheckOutput { title: &check.title, summary: &check.summary },
    };
    let request = match existing {
        Some(id) => http().patch(format!("{API}/repos/{repo}/check-runs/{id}")),
        None => http().post(format!("{API}/repos/{repo}/check-runs")),
    };
    let response = request
        .bearer_auth(token)
        .header("accept", "application/vnd.github+json")
        .json(&body)
        .send()
        .await
        .map_err(err)?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(err(format!("check run: HTTP {status}: {}", body.chars().take(300).collect::<String>())));
    }
    let created: Value = response.json().await.map_err(err)?;
    created["id"].as_i64().map(|i| i.to_string()).ok_or_else(|| err("a check run without an id"))
}

/// Create or edit the App's comment on a pull request (an issue comment). A comment someone deleted is made again.
///
/// # Errors
/// When GitHub refuses the request.
pub async fn upsert_pr_comment(
    settings: &GithubSettings,
    repo: &str,
    installation: &str,
    pr_number: i32,
    existing: Option<&str>,
    body: &str,
) -> Result<String> {
    let token = installation_token(settings, installation).await?;
    let send = |request: reqwest::RequestBuilder| {
        request
            .bearer_auth(&token)
            .header("accept", "application/vnd.github+json")
            .json(&serde_json::json!({ "body": body }))
            .send()
    };
    if let Some(id) = existing {
        let response = send(http().patch(format!("{API}/repos/{repo}/issues/comments/{id}"))).await.map_err(err)?;
        if response.status().is_success() {
            return Ok(id.to_string());
        }
        if response.status() != reqwest::StatusCode::NOT_FOUND {
            return Err(err(format!("PR comment: HTTP {}", response.status())));
        }
    }
    let response = send(http().post(format!("{API}/repos/{repo}/issues/{pr_number}/comments"))).await.map_err(err)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(err(format!("PR comment: HTTP {status}: {}", text.chars().take(300).collect::<String>())));
    }
    let created: Value = response.json().await.map_err(err)?;
    created["id"].as_i64().map(|i| i.to_string()).ok_or_else(|| err("a comment without an id"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_githubs_signature() {
        let mut mac = Hmac::<Sha256>::new_from_slice(b"secret").unwrap();
        mac.update(b"{}");
        let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
        assert!(signed("secret", &sig, b"{}"));
        assert!(!signed("other", &sig, b"{}"));
        assert!(!signed("secret", &sig, b"{ }"));
        assert!(!signed("secret", "sha1=00", b"{}"));
    }

    #[test]
    fn reads_permissions() {
        let flags =
            serde_json::json!({ "admin": false, "maintain": false, "push": true, "triage": true, "pull": true });
        assert_eq!(permission_from_flags(&flags), Some(Permission::Write));
        assert_eq!(permission_from_flags(&serde_json::json!({})), None);
        assert_eq!(permission_from("maintain"), Some(Permission::Maintain));
        assert_eq!(permission_from("none"), None);
    }

    #[test]
    fn reads_closed_and_reopened_pull_requests_and_deleted_branches() {
        let repo = serde_json::json!({ "full_name": "acme/web" });
        let pr = |action: &str, merged: bool| {
            serde_json::json!({ "action": action, "repository": repo,
                "pull_request": { "merged": merged, "head": { "ref": "feature" }, "base": { "ref": "main" } } })
        };
        let web = Repository::parse("acme/web").unwrap();
        assert_eq!(
            read_event("pull_request", &pr("closed", false)).unwrap(),
            ForgeEvent::Closed { repository: web.clone(), branch: "feature".into(), why: "pull_request" }
        );
        assert_eq!(
            read_event("pull_request", &pr("reopened", false)).unwrap(),
            ForgeEvent::Reopened { repository: web.clone(), branch: "feature".into() }
        );
        assert_eq!(
            read_event("delete", &serde_json::json!({ "ref": "feature", "ref_type": "branch", "repository": repo }))
                .unwrap(),
            ForgeEvent::Closed { repository: web.clone(), branch: "feature".into(), why: "branch_deleted" }
        );
        assert_eq!(
            read_event("delete", &serde_json::json!({ "ref": "v1", "ref_type": "tag", "repository": repo })).unwrap(),
            ForgeEvent::Ignored
        );
        assert_eq!(
            read_event(
                "push",
                &serde_json::json!({ "ref": "refs/heads/feature", "deleted": true, "repository": repo })
            )
            .unwrap(),
            ForgeEvent::Closed { repository: web, branch: "feature".into(), why: "branch_deleted" }
        );
        assert_eq!(
            read_event("push", &serde_json::json!({ "ref": "refs/tags/v1", "deleted": true, "repository": repo }))
                .unwrap(),
            ForgeEvent::Ignored
        );
    }

    #[test]
    fn reads_membership_events() {
        let event = serde_json::json!({ "action": "removed", "member": { "id": 7, "login": "octo" } });
        assert_eq!(read_event("member", &event).unwrap(), ForgeEvent::Access { people: vec!["7".into()] });
        let event = serde_json::json!({ "action": "member_removed", "membership": { "user": { "id": 8 } } });
        assert_eq!(read_event("organization", &event).unwrap(), ForgeEvent::Access { people: vec!["8".into()] });
        let event = serde_json::json!({ "action": "added_to_repository", "installation": { "id": 5 } });
        assert_eq!(read_event("team", &event).unwrap(), ForgeEvent::AccessAll { installation: "5".into() });
        assert_eq!(read_event("push", &serde_json::json!({})).unwrap(), ForgeEvent::Ignored);
    }

    #[test]
    fn a_merged_fork_pull_request_names_its_branch_by_the_fork() {
        let merged = |head_repo: &str| {
            let event = serde_json::json!({
                "action": "closed",
                "repository": { "full_name": "acme/web" },
                "pull_request": {
                    "merged": true, "merge_commit_sha": "abc",
                    "head": { "ref": "main", "label": "octocat:main", "repo": { "full_name": head_repo } },
                    "base": { "ref": "main" },
                },
            });
            match read_event("pull_request", &event).unwrap() {
                ForgeEvent::Merged { head, .. } => head,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(merged("octocat/web"), "octocat:main");
        assert_eq!(merged("acme/web"), "main");
    }
}
