//! GitLab (gitlab.com and self-managed instances): sign-in with GitLab OAuth, project access levels, commit statuses,
//! merge request notes and project webhooks, through GitLab's REST API (v4).
//!
//! GitLab has no app installations: server-side calls (permission checks, statuses, notes) use a token VisualCI holds
//! for the project, passed in here as `token`.

use loco_rs::prelude::*;
use serde::Deserialize;
use serde_json::Value;

use super::{Check, ForgeEvent, ForgeKind, Identity, Permission, Repository, SignIn};
use crate::settings::GitlabSettings;

const USER_AGENT: &str = "visualci";

/// Public addresses only, no redirects, time limits: an organization's admin chooses a self-managed instance's URL.
fn http() -> reqwest::Client {
    super::outbound::client(USER_AGENT)
}

fn err(e: impl std::fmt::Display) -> Error {
    Error::string(&format!("GitLab: {e}"))
}

/// The instance's base URL, without a trailing slash: `https://gitlab.com`.
fn base(settings: &GitlabSettings) -> &str {
    settings.base_url.trim_end_matches('/')
}

/// A project's ID for the API: its path, URL-encoded (`group%2Fsub%2Fproject`).
fn project_id(path: &str) -> String {
    url::form_urlencoded::byte_serialize(path.as_bytes()).collect()
}

/// GET an API path (`/projects/...`) as JSON, with a token; `None` on 404.
async fn get(settings: &GitlabSettings, token: &str, path: &str) -> Result<Option<Value>> {
    let response =
        http().get(format!("{}/api/v4{path}", base(settings))).bearer_auth(token).send().await.map_err(err)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(err(format!("GET {path}: HTTP {}", response.status())));
    }
    Ok(Some(super::outbound::json(response).await.map_err(err)?))
}

/// Every page of a list (GitLab pages with `page` and `per_page`, up to 100).
async fn all_pages(settings: &GitlabSettings, token: &str, path: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    for page in 1..=50 {
        let sep = if path.contains('?') { '&' } else { '?' };
        let Some(v) = get(settings, token, &format!("{path}{sep}per_page=100&page={page}")).await? else { break };
        let batch = v.as_array().cloned().unwrap_or_default();
        let done = batch.len() < 100;
        items.extend(batch);
        if done {
            break;
        }
    }
    Ok(items)
}

/// GitLab's access level as a permission: Owner (50) → admin, Maintainer (40) → maintain, Developer (30) → write,
/// Reporter (20) → read. Guests (10), Planners (15) and minimal access (5) get nothing: on a private project they
/// can't read the code.
#[must_use]
pub const fn permission_from_level(level: i64) -> Option<Permission> {
    match level {
        50.. => Some(Permission::Admin),
        40..=49 => Some(Permission::Maintain),
        30..=39 => Some(Permission::Write),
        20..=29 => Some(Permission::Read),
        _ => None,
    }
}

/// The higher of a project's direct and group access levels (`permissions.project_access`, `.group_access`).
fn level_of(project: &Value) -> i64 {
    let p = &project["permissions"];
    [&p["project_access"]["access_level"], &p["group_access"]["access_level"]]
        .into_iter()
        .filter_map(Value::as_i64)
        .max()
        .unwrap_or(0)
}

/// The URL that starts GitLab sign-in.
#[must_use]
pub fn authorize_url(settings: &GitlabSettings, redirect_uri: &str, state: &str) -> String {
    let mut url = url::Url::parse(&format!("{}/oauth/authorize", base(settings))).expect("a base URL");
    url.query_pairs_mut()
        .append_pair("client_id", &settings.client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", "read_user read_api")
        .append_pair("state", state);
    url.to_string()
}

/// Exchange an OAuth code for the person, their verified email, and every project they're a member of (directly or
/// through a group) with their permission on it.
///
/// # Errors
/// When the code is invalid or GitLab can't be reached.
pub async fn sign_in(settings: &GitlabSettings, code: &str, redirect_uri: &str) -> Result<SignIn> {
    #[derive(Deserialize)]
    struct TokenResponse {
        access_token: Option<String>,
        error_description: Option<String>,
        error: Option<String>,
    }
    let response = http()
        .post(format!("{}/oauth/token", base(settings)))
        .form(&[
            ("client_id", settings.client_id.as_str()),
            ("client_secret", settings.client_secret.as_str()),
            ("code", code),
            ("grant_type", "authorization_code"),
            ("redirect_uri", redirect_uri),
        ])
        .send()
        .await
        .map_err(err)?;
    let token: TokenResponse = super::outbound::json(response).await.map_err(err)?;
    let token = token
        .access_token
        .ok_or_else(|| err(token.error_description.or(token.error).unwrap_or_else(|| "no access token".into())))?;
    let user = get(settings, &token, "/user").await?.ok_or_else(|| err("no user"))?;
    let mut identity = identity(&user)?;
    identity.site = settings.site.clone();
    let mut repositories = Vec::new();
    for project in all_pages(settings, &token, "/projects?membership=true&min_access_level=20&simple=false").await? {
        let (Some(repository), Some(permission)) = (
            project["web_url"].as_str().and_then(|u| repository(settings, u)),
            permission_from_level(level_of(&project)),
        ) else {
            continue;
        };
        repositories.push((repository, permission));
    }
    Ok(SignIn { identity, repositories })
}

/// The person `/user` describes. GitLab lists only confirmed addresses' other emails to their owner, so the primary
/// address counts when the account is confirmed.
fn identity(user: &Value) -> Result<Identity> {
    let id = user["id"].as_i64().ok_or_else(|| err("a user without an id"))?;
    let confirmed = !user["confirmed_at"].is_null();
    let verified_emails = [user["email"].as_str(), user["commit_email"].as_str()]
        .into_iter()
        .flatten()
        .filter(|_| confirmed)
        .map(str::to_lowercase)
        .fold(Vec::new(), |mut v, e| {
            if !e.is_empty() && !v.contains(&e) {
                v.push(e);
            }
            v
        });
    Ok(Identity {
        forge: ForgeKind::Gitlab,
        id: id.to_string(),
        login: user["username"].as_str().unwrap_or_default().to_string(),
        name: user["name"].as_str().map(str::to_string),
        avatar_url: user["avatar_url"].as_str().map(str::to_string),
        verified_emails,
        site: String::new(),
    })
}

/// A project's web URL on this instance as a repository.
fn repository(settings: &GitlabSettings, web_url: &str) -> Option<Repository> {
    Repository::parse_gitlab(web_url).filter(|r| r.site_url().eq_ignore_ascii_case(base(settings)))
}

/// A person's permission on a project (`group/sub/project`), inherited access included. GitLab names members by user
/// ID, so the login is looked up first.
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn permission(
    settings: &GitlabSettings,
    path: &str,
    token: &str,
    user_id: &str,
) -> Result<Option<Permission>> {
    let Ok(user_id) = user_id.parse::<i64>() else { return Ok(None) };
    let member = get(settings, token, &format!("/projects/{}/members/all/{user_id}", project_id(path))).await?;
    Ok(member.and_then(|m| m["access_level"].as_i64()).and_then(permission_from_level))
}

/// A check as a commit status: `pending`, `running`, `success`, `failed` (or `canceled`). A neutral result (local,
/// superseded) passes: it shouldn't block a merge.
#[must_use]
pub fn status_state(check: &Check) -> &'static str {
    match (check.status.as_str(), check.conclusion.as_deref()) {
        ("queued", _) => "pending",
        ("completed", Some("success" | "neutral")) => "success",
        ("completed", Some("cancelled" | "canceled")) => "canceled",
        ("completed", _) => "failed",
        _ => "running",
    }
}

/// Set the VisualCI commit status on a commit. GitLab keeps one status per name and commit, so there's no ID to
/// remember: it returns the status's name.
///
/// # Errors
/// When GitLab refuses it.
pub async fn report_status(settings: &GitlabSettings, path: &str, token: &str, check: &Check) -> Result<String> {
    let description: String = check.title.chars().take(255).collect();
    let response = http()
        .post(format!("{}/api/v4/projects/{}/statuses/{}", base(settings), project_id(path), check.head_sha))
        .bearer_auth(token)
        .json(&serde_json::json!({
            "state": status_state(check),
            "name": check.name,
            "target_url": check.details_url,
            "description": description,
        }))
        .send()
        .await
        .map_err(err)?;
    let status = response.status();
    // Setting the state a status already has is refused ("Cannot transition status via :run from :running").
    if status == reqwest::StatusCode::BAD_REQUEST {
        let text = response.text().await.unwrap_or_default();
        if text.contains("Cannot transition status") {
            return Ok(check.name.clone());
        }
        return Err(err(format!("commit status: HTTP {status}: {}", text.chars().take(300).collect::<String>())));
    }
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(err(format!("commit status: HTTP {status}: {}", text.chars().take(300).collect::<String>())));
    }
    Ok(check.name.clone())
}

/// Create or edit VisualCI's note on a merge request. A note someone deleted is made again.
///
/// # Errors
/// When GitLab refuses it.
pub async fn upsert_mr_note(
    settings: &GitlabSettings,
    path: &str,
    token: &str,
    iid: i32,
    existing: Option<&str>,
    body: &str,
) -> Result<String> {
    let notes = format!("{}/api/v4/projects/{}/merge_requests/{iid}/notes", base(settings), project_id(path));
    let send =
        |request: reqwest::RequestBuilder| request.bearer_auth(token).json(&serde_json::json!({ "body": body })).send();
    if let Some(id) = existing {
        let response = send(http().put(format!("{notes}/{id}"))).await.map_err(err)?;
        if response.status().is_success() {
            return Ok(id.to_string());
        }
        if response.status() != reqwest::StatusCode::NOT_FOUND {
            return Err(err(format!("MR note: HTTP {}", response.status())));
        }
    }
    let response = send(http().post(&notes)).await.map_err(err)?;
    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(err(format!("MR note: HTTP {status}: {}", text.chars().take(300).collect::<String>())));
    }
    let created: Value = super::outbound::json(response).await.map_err(err)?;
    created["id"].as_i64().map(|i| i.to_string()).ok_or_else(|| err("a note without an id"))
}

/// One webhook delivery (`X-Gitlab-Event`) as a [`ForgeEvent`], with the project it's about when it names one.
/// Checking `X-Gitlab-Token` is the caller's: each project's hook has its own secret.
///
/// # Errors
/// `BadRequest` for a merged merge request without its branches or merge commit.
pub fn read_event(kind: &str, event: &Value) -> Result<ForgeEvent> {
    let project = || {
        let id = event["project"]["id"].as_i64().map(|i| i.to_string());
        event["project"]["web_url"].as_str().and_then(Repository::parse_gitlab).map(|r| r.with_id(id))
    };
    let person = |v: &Value| v.as_i64().map(|i| vec![i.to_string()]).unwrap_or_default();
    Ok(match kind {
        "Merge Request Hook" if event["object_attributes"]["action"] == "merge" => {
            let mr = &event["object_attributes"];
            // A squash merge's commit is the squash commit; otherwise the merge commit (or, fast-forwarded, the head).
            let merge = [&mr["merge_commit_sha"], &mr["squash_commit_sha"], &mr["last_commit"]["id"]]
                .into_iter()
                .find_map(|v| v.as_str().filter(|s| !s.is_empty()));
            let (Some(repository), Some(head), Some(base), Some(merge)) =
                (project(), mr["source_branch"].as_str(), mr["target_branch"].as_str(), merge)
            else {
                return Err(Error::BadRequest("a merged merge request without its branches or merge commit".into()));
            };
            // A fork's branch is named `<fork path>:<branch>` (the CLI names it so too): a fork's `feature` is never the
            // project's own `feature`, whose approvals the merge would otherwise carry over.
            let head = match mr["source"]["path_with_namespace"].as_str() {
                Some(fork) if mr["source_project_id"] != mr["target_project_id"] => format!("{fork}:{head}"),
                _ => head.to_string(),
            };
            ForgeEvent::Merged { repository, head, base: base.to_string(), merge_commit: merge.to_string() }
        }
        "Merge Request Hook" if matches!(event["object_attributes"]["action"].as_str(), Some("close" | "reopen")) => {
            let mr = &event["object_attributes"];
            let head = mr["source_branch"].as_str().map(|head| match mr["source"]["path_with_namespace"].as_str() {
                Some(fork) if mr["source_project_id"] != mr["target_project_id"] => format!("{fork}:{head}"),
                _ => head.to_string(),
            });
            match (project(), head) {
                (Some(repository), Some(branch)) if mr["action"] == "close" => {
                    ForgeEvent::Closed { repository, branch, why: "pull_request" }
                }
                (Some(repository), Some(branch)) => ForgeEvent::Reopened { repository, branch },
                _ => ForgeEvent::Ignored,
            }
        }
        // A branch deleted: a push whose new commit is all zeros.
        "Push Hook" if event["after"].as_str().is_some_and(|a| !a.is_empty() && a.bytes().all(|b| b == b'0')) => {
            match (project(), event["ref"].as_str().and_then(|r| r.strip_prefix("refs/heads/"))) {
                (Some(repository), Some(branch)) => {
                    ForgeEvent::Closed { repository, branch: branch.to_string(), why: "branch_deleted" }
                }
                _ => ForgeEvent::Ignored,
            }
        }
        // Group membership changed (a group webhook): `user_add_to_group`, `user_remove_from_group`,
        // `user_update_for_group`, `user_access_request_*`.
        "Member Hook" => ForgeEvent::Access { people: person(&event["user_id"]) },
        _ => ForgeEvent::Ignored,
    })
}

/// Whether a delivery's `X-Gitlab-Token` is the hook's secret, compared in constant time.
#[must_use]
pub fn token_matches(secret: &str, header: &str) -> bool {
    let (a, b) = (secret.as_bytes(), header.as_bytes());
    !a.is_empty() && a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The `installation` of a gitlab.com project VisualCI reaches through its bot user.
pub const BOT: &str = "bot";

/// The `installation` of a self-managed GitLab project VisualCI reaches with an access token its admin pasted.
pub const TOKEN: &str = "token";

/// Days until the bot's token expires (`None`: it never does). GitLab tokens last at most a year, and an expired one
/// stops every status, note and access check, so the hourly sync warns a month ahead.
///
/// # Errors
/// When the token is missing, revoked or already expired, or GitLab can't be reached.
pub async fn bot_token_days_left(settings: &GitlabSettings) -> Result<Option<i64>> {
    let token = token(settings, BOT)?;
    let me = get(settings, token, "/personal_access_tokens/self")
        .await?
        .ok_or_else(|| err("the bot's token isn't known to GitLab"))?;
    if me["active"] == false || me["revoked"] == true {
        return Err(err("the bot's token is revoked or expired"));
    }
    let Some(expires) = me["expires_at"].as_str() else { return Ok(None) };
    let date = chrono::NaiveDate::parse_from_str(expires, "%Y-%m-%d").map_err(err)?;
    Ok(Some((date - chrono::Utc::now().date_naive()).num_days()))
}

/// The token for a project's `installation`: the bot's on gitlab.com.
///
/// # Errors
/// When the bot isn't configured, or the installation is one VisualCI doesn't know.
pub fn token<'a>(settings: &'a GitlabSettings, installation: &str) -> Result<&'a str> {
    match installation {
        // The bot's token on gitlab.com; a self-managed project's own access token (`Forge::for_project`).
        BOT | TOKEN => settings.bot_token.as_deref().ok_or_else(|| err("no token for this project")),
        other => Err(err(format!("unknown access {other:?}"))),
    }
}

/// The bot user's access level on a project (`group/sub/project`), when it's a member.
///
/// # Errors
/// When GitLab can't be reached or refuses the bot's token.
pub async fn bot_level(settings: &GitlabSettings, path: &str) -> Result<Option<i64>> {
    let token = token(settings, BOT)?;
    Ok(get(settings, token, &format!("/projects/{}", project_id(path))).await?.map(|p| level_of(&p)).filter(|l| *l > 0))
}

/// Whether a branch exists in a project (`None` when the project can't be seen).
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn branch_exists(settings: &GitlabSettings, path: &str, token: &str, branch: &str) -> Result<Option<bool>> {
    if get(settings, token, &format!("/projects/{}", project_id(path))).await?.is_none() {
        return Ok(None);
    }
    let encoded: String = url::form_urlencoded::byte_serialize(branch.as_bytes()).collect();
    Ok(Some(
        get(settings, token, &format!("/projects/{}/repository/branches/{encoded}", project_id(path))).await?.is_some(),
    ))
}

/// Whether a project is public and which licence GitLab detected, as an SPDX id where it's one VisualCI knows
/// (GitLab names licences by a lowercase key: `mit`, `apache-2.0`).
///
/// # Errors
/// When GitLab can't be reached or refuses the token.
pub async fn visibility(
    settings: &GitlabSettings,
    path: &str,
    token: &str,
) -> Result<Option<crate::forge::Visibility>> {
    let project = get(settings, token, &format!("/projects/{}?license=true", project_id(path))).await?;
    Ok(project.map(|p| crate::forge::Visibility {
        id: p["id"].as_i64().map(|i| i.to_string()),
        public: p["visibility"] == "public",
        licence: p["license"]["key"].as_str().map(|key| {
            crate::open_source::OSI_LICENCES
                .iter()
                .find(|l| l.eq_ignore_ascii_case(key))
                .map_or_else(|| key.to_string(), |l| (*l).to_string())
        }),
    }))
}

/// The bot's access to a project as an installation: a Developer or higher can post statuses and notes.
///
/// # Errors
/// When GitLab can't be reached.
pub async fn installation_for(settings: &GitlabSettings, path: &str) -> Result<Option<String>> {
    Ok(bot_level(settings, path).await?.filter(|l| *l >= 30).map(|_| BOT.to_string()))
}

/// Add VisualCI's webhook to a project (merge request events, with its secret), or give the one already at VisualCI's
/// URL this secret (a project linked again, or relinked from another VisualCI project). `false` when the token can't
/// manage the project's hooks (a Developer, not a Maintainer).
///
/// # Errors
/// When GitLab can't be reached.
pub async fn ensure_hook(settings: &GitlabSettings, path: &str, token: &str, url: &str, secret: &str) -> Result<bool> {
    let hooks = format!("{}/api/v4/projects/{}/hooks", base(settings), project_id(path));
    let response = http().get(&hooks).bearer_auth(token).send().await.map_err(err)?;
    if matches!(response.status().as_u16(), 401 | 403 | 404) {
        return Ok(false);
    }
    let existing: Vec<Value> = super::outbound::json(response).await.map_err(err)?;
    let request = match existing.iter().find(|h| h["url"] == url).and_then(|h| h["id"].as_i64()) {
        Some(id) => http().put(format!("{hooks}/{id}")),
        None => http().post(&hooks),
    };
    let response = request
        .bearer_auth(token)
        .json(&serde_json::json!({
            "url": url,
            "token": secret,
            "merge_requests_events": true,
            // Pushes only for branches deleted (`after` all zeros): their builds stop waiting for review.
            "push_events": true,
            "enable_ssl_verification": url.starts_with("https://"),
        }))
        .send()
        .await
        .map_err(err)?;
    if matches!(response.status().as_u16(), 401 | 403) {
        return Ok(false);
    }
    if !response.status().is_success() {
        return Err(err(format!("adding the webhook: HTTP {}", response.status())));
    }
    Ok(true)
}

/// How to give VisualCI access to a gitlab.com project.
#[must_use]
pub fn install_hint(settings: &GitlabSettings, path: &str) -> String {
    format!(
        "invite @{} to {} as a Developer ({}/{}/-/project_members), then link it",
        settings.bot_username.as_deref().unwrap_or("visualci"),
        path,
        base(settings),
        path
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_access_levels() {
        assert_eq!(permission_from_level(50), Some(Permission::Admin));
        assert_eq!(permission_from_level(40), Some(Permission::Maintain));
        assert_eq!(permission_from_level(30), Some(Permission::Write));
        assert_eq!(permission_from_level(20), Some(Permission::Read));
        assert_eq!(permission_from_level(15), None, "a Planner can't read the code");
        assert_eq!(permission_from_level(10), None, "nor a Guest");
        let p = serde_json::json!({ "permissions": { "project_access": { "access_level": 20 }, "group_access": { "access_level": 40 } } });
        assert_eq!(level_of(&p), 40, "the group's access counts");
    }

    #[test]
    fn reads_identities() {
        let s = GitlabSettings {
            base_url: "https://gitlab.com".into(),
            client_id: "c".into(),
            client_secret: "s".into(),
            bot_token: None,
            bot_username: None,
            site: String::new(),
        };
        let user = serde_json::json!({ "id": 9, "username": "ada", "name": "Ada", "email": "Ada@Example.com",
            "commit_email": "ada@example.com", "confirmed_at": "2020-01-01T00:00:00Z" });
        let i = identity(&user).unwrap();
        assert_eq!(
            (i.id.as_str(), i.login.as_str(), i.verified_emails.clone()),
            ("9", "ada", vec!["ada@example.com".to_string()])
        );
        let unconfirmed =
            serde_json::json!({ "id": 9, "username": "ada", "email": "ada@example.com", "confirmed_at": null });
        assert!(identity(&unconfirmed).unwrap().verified_emails.is_empty());
        assert!(repository(&s, "https://gitlab.com/acme/web/app").is_some());
        assert!(repository(&s, "https://github.com/acme/web").is_none());
    }

    #[test]
    fn maps_checks_to_statuses() {
        let check = |status: &str, conclusion: Option<&str>| Check {
            name: "VisualCI".into(),
            head_sha: "abc".into(),
            status: status.into(),
            conclusion: conclusion.map(str::to_string),
            details_url: String::new(),
            title: String::new(),
            summary: String::new(),
        };
        assert_eq!(status_state(&check("queued", None)), "pending");
        assert_eq!(status_state(&check("in_progress", None)), "running");
        assert_eq!(status_state(&check("completed", Some("success"))), "success");
        assert_eq!(status_state(&check("completed", Some("neutral"))), "success");
        assert_eq!(status_state(&check("completed", Some("failure"))), "failed");
    }

    #[test]
    fn reads_merge_and_member_events() {
        let merged = serde_json::json!({
            "object_kind": "merge_request",
            "project": { "web_url": "https://gitlab.com/acme/web/app" },
            "object_attributes": { "action": "merge", "source_branch": "feat", "target_branch": "main",
                "merge_commit_sha": null, "squash_commit_sha": "5q5q", "last_commit": { "id": "head" } },
        });
        let ForgeEvent::Merged { repository, head, base, merge_commit } =
            read_event("Merge Request Hook", &merged).unwrap()
        else {
            panic!("a merge")
        };
        assert_eq!(
            (repository.path.as_str(), head.as_str(), base.as_str(), merge_commit.as_str()),
            ("acme/web/app", "feat", "main", "5q5q"),
            "a squash merge lands as its squash commit"
        );
        // From a fork: the fork's branch, never the project's own branch of that name.
        let fork = serde_json::json!({
            "project": { "web_url": "https://gitlab.com/acme/web/app" },
            "object_attributes": { "action": "merge", "source_branch": "feat", "target_branch": "main",
                "merge_commit_sha": "m", "source_project_id": 2, "target_project_id": 1,
                "source": { "path_with_namespace": "mallory/app" } },
        });
        let ForgeEvent::Merged { head, .. } = read_event("Merge Request Hook", &fork).unwrap() else {
            panic!("a merge")
        };
        assert_eq!(head, "mallory/app:feat");
        let opened = serde_json::json!({ "object_attributes": { "action": "open" } });
        assert_eq!(read_event("Merge Request Hook", &opened).unwrap(), ForgeEvent::Ignored);
        let member = serde_json::json!({ "event_name": "user_remove_from_group", "user_id": 41 });
        assert_eq!(read_event("Member Hook", &member).unwrap(), ForgeEvent::Access { people: vec!["41".into()] });
        assert_eq!(read_event("Push Hook", &serde_json::json!({})).unwrap(), ForgeEvent::Ignored);
    }

    #[test]
    fn reads_closed_and_reopened_merge_requests_and_deleted_branches() {
        let project = serde_json::json!({ "web_url": "https://gitlab.com/acme/web" });
        let mr = |action: &str| {
            serde_json::json!({ "project": project, "object_attributes": {
                "action": action, "source_branch": "feature", "target_branch": "main",
                "source_project_id": 1, "target_project_id": 1 } })
        };
        let web = Repository::parse_gitlab("https://gitlab.com/acme/web").unwrap();
        assert_eq!(
            read_event("Merge Request Hook", &mr("close")).unwrap(),
            ForgeEvent::Closed { repository: web.clone(), branch: "feature".into(), why: "pull_request" }
        );
        assert_eq!(
            read_event("Merge Request Hook", &mr("reopen")).unwrap(),
            ForgeEvent::Reopened { repository: web.clone(), branch: "feature".into() }
        );
        let push = |after: &str| serde_json::json!({ "project": project, "ref": "refs/heads/feature", "after": after });
        assert_eq!(
            read_event("Push Hook", &push("0000000000000000000000000000000000000000")).unwrap(),
            ForgeEvent::Closed { repository: web, branch: "feature".into(), why: "branch_deleted" }
        );
        assert_eq!(read_event("Push Hook", &push("1a2b3c")).unwrap(), ForgeEvent::Ignored);
    }

    #[test]
    fn checks_the_hook_token() {
        assert!(token_matches("s3cret", "s3cret"));
        assert!(!token_matches("s3cret", "s3cre"));
        assert!(!token_matches("", ""));
    }
}
