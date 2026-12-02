//! GitLab webhooks (sc-8900, the forge side), ported from today's server: each linked GitLab project has its own hook,
//! at its own URL (`/webhooks/gitlab/<project id>`) with its own secret (`secrets::webhook_secret`), which VisualCI adds
//! when its bot or the project's access token is a Maintainer, and otherwise shows on the project's page to add by
//! hand. A delivery acts on that project alone: several organizations' projects may link one repository, and each
//! project's admins see its secret, so a delivery that reached every project linking the repository would let any of
//! them forge merges into the others.
//!
//! - `POST /webhooks/gitlab/{project}`: a delivery (merge requests merged, closed or reopened; branches deleted);
//! - `POST /api/ui/orgs/{org}/projects/{project}/gitlab-webhook`: add the hook now (admins).

use laravel::auth::Authenticated;
use laravel::db;
use laravel::http::client;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::events::{BranchClosed, BranchReopened, PullRequestMerged};
use super::gitlab::{self, GitlabBot, GitlabConfig};
use super::webhooks::ForgeEvent;
use super::{ForgeKind, Repository};
use crate::models::{Project, User};

pub fn routes(route: &mut Router) {
    route.get("/api/ui/orgs/{org}/projects/{project}/gitlab-webhook", show);
    route.post("/api/ui/orgs/{org}/projects/{project}/gitlab-webhook", add);
}

/// A GitLab project's webhook as its page shows it: the URL, and for admins its secret, to add it by hand when VisualCI
/// can't (its bot or token a Developer rather than a Maintainer); when it last worked. `None` for other projects.
#[must_use]
pub fn webhook_json(project: &Project, admin: bool) -> Option<Value> {
    (project.forge.as_deref() == Some(ForgeKind::Gitlab.as_str())).then(|| {
        json!({
            "url": hook_url(project),
            "secret": if admin { crate::secrets::webhook_secret(&project.pid) } else { None },
            "working_since": project.forge_webhook_at.map(|t| t.to_string()),
        })
    })
}

/// An organization's project by slug, for its admins.
async fn admins_project(user: &User, org: &str, slug: &str, action: &str) -> laravel::Result<Project> {
    let (org_id, _) = crate::auth::invitations::admin_org(user, org, action).await?;
    db::query!("SELECT * FROM projects WHERE organization_id = {org_id} AND slug = {slug}")
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// `GET /api/ui/orgs/{org}/projects/{project}/gitlab-webhook` (admins): the hook's URL and secret.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Params((org, slug)): Params<(String, String)>,
) -> laravel::Result<Json<Value>> {
    let project = admins_project(&user, &org, &slug, "see the project's webhook").await?;
    Ok(Json(json!({ "gitlab_webhook": webhook_json(&project, true) })))
}

/// The `installation` of a self-managed GitLab project, reached with an access token its admin pasted.
pub const TOKEN: &str = "token";

/// How VisualCI reaches a linked GitLab project: the base URL of its GitLab, a token, and the repository. `None` when
/// the project isn't on GitLab, or its GitLab isn't set up here (the bot's token missing, the organization's instance
/// removed, or its stored token unreadable).
///
/// # Errors
/// On a database error.
pub async fn access(project: &Project) -> laravel::Result<Option<(String, String, Repository)>> {
    let Some(url) = project.repository_url.as_deref() else { return Ok(None) };
    let Some(repository) = Repository::parse_gitlab(url) else { return Ok(None) };
    if project.forge.as_deref() != Some(ForgeKind::Gitlab.as_str()) {
        return Ok(None);
    }
    let repository = repository.with_id(project.repository_id.clone());
    match project.forge_installation.as_deref() {
        Some(gitlab::BOT) => {
            let config = laravel::config();
            let (Some(gitlab), Some(bot)) = (config.get::<GitlabConfig>(), config.get::<GitlabBot>()) else {
                return Ok(None);
            };
            let base = gitlab.url.trim_end_matches('/').to_string();
            let Some(token) = bot.token.clone().filter(|_| repository.site_url().eq_ignore_ascii_case(&base)) else {
                return Ok(None);
            };
            Ok(Some((base, token, repository)))
        }
        Some(TOKEN) => {
            let Some(instance) = super::instances::for_site(project.organization_id, repository.site_url()).await?
            else {
                return Ok(None);
            };
            let token = project.forge_token_enc.as_deref().and_then(crate::secrets::decrypt);
            Ok(token.map(|token| (instance.base_url, token, repository)))
        }
        _ => Ok(None),
    }
}

/// The hook's URL for a project, on the API's host.
#[must_use]
pub fn hook_url(project: &Project) -> String {
    let hosts = laravel::config().get::<crate::http::hosts::HostUrls>().cloned();
    let api = hosts.and_then(|h| h.api).unwrap_or_else(|| laravel::config().app.url.clone());
    format!("{}/webhooks/gitlab/{}", api.trim_end_matches('/'), project.pid)
}

/// Add VisualCI's webhook to a project (merge request and push events, with its secret), or give the one already at
/// VisualCI's URL this secret (a project linked again). `false` when the token can't manage the project's hooks (a
/// Developer, not a Maintainer).
///
/// # Errors
/// When GitLab can't be reached or refuses for another reason.
pub async fn ensure_hook(base: &str, token: &str, path: &str, url: &str, secret: &str) -> laravel::Result<bool> {
    let base = base.trim_end_matches('/');
    let project: String = url::form_urlencoded::byte_serialize(path.as_bytes()).collect();
    let hooks = format!("{base}/api/v4/projects/{project}/hooks");
    let (status, existing) = super::outbound::send_json(client::get(&hooks).token(token).accept_json(), base).await?;
    if matches!(status, 401 | 403 | 404) {
        return Ok(false);
    }
    if !(200..300).contains(&status) {
        return Err(laravel::Error::msg(format!("listing the project's webhooks: HTTP {status}")));
    }
    let id = existing.as_array().into_iter().flatten().find(|h| h["url"] == url).and_then(|h| h["id"].as_i64());
    let request = match id {
        Some(id) => client::put(format!("{hooks}/{id}")),
        None => client::post(&hooks),
    };
    let body = json!({
        "url": url,
        "token": secret,
        "merge_requests_events": true,
        // Pushes only for branches deleted (`after` all zeros): their builds stop waiting for review
        "push_events": true,
        "enable_ssl_verification": url.starts_with("https://"),
    });
    let (status, _) = super::outbound::send(request.token(token).json(body), base).await?;
    match status {
        200..300 => Ok(true),
        401 | 403 => Ok(false),
        _ => Err(laravel::Error::msg(format!("adding the webhook: HTTP {status}"))),
    }
}

/// Add a GitLab project's webhook, when it has none working yet. Returns whether it was added (`false`: it had one,
/// it isn't a GitLab project VisualCI reaches, this server has no `VISUALCI_SECRETS_KEY`, or the token is a Developer
/// rather than a Maintainer and can't manage hooks).
///
/// # Errors
/// When GitLab can't be reached; database errors.
pub async fn add_webhook(project: &Project) -> laravel::Result<bool> {
    if project.forge_webhook_at.is_some() {
        return Ok(false);
    }
    let Some(secret) = crate::secrets::webhook_secret(&project.pid) else { return Ok(false) };
    let Some((base, token, repository)) = access(project).await? else { return Ok(false) };
    if !ensure_hook(&base, &token, &repository.path, &hook_url(project), &secret).await? {
        return Ok(false);
    }
    let id = project.id;
    db::query!("UPDATE projects SET forge_webhook_at = now() WHERE id = {id}").update().await?;
    tracing::info!(project_id = id, repo = repository.path, "GitLab webhook added");
    Ok(true)
}

/// The hourly run's part: GitLab projects whose webhook isn't working yet, whose bot or token may have become a
/// Maintainer since they were linked, get it now. Returns how many did.
///
/// # Errors
/// On a database error (one project's GitLab failing is logged, not an error).
pub async fn add_waiting() -> laravel::Result<usize> {
    let waiting: Vec<Project> =
        db::query!("SELECT * FROM projects WHERE forge = 'gitlab' AND forge_webhook_at IS NULL ORDER BY id LIMIT 500")
            .select_as()
            .await?;
    let mut added = 0;
    for project in &waiting {
        match add_webhook(project).await {
            Ok(true) => added += 1,
            Ok(false) => {}
            Err(e) => tracing::warn!(project_id = project.id, error = %e, "adding a GitLab webhook"),
        }
    }
    Ok(added)
}

/// `POST /api/ui/orgs/{org}/projects/{project}/gitlab-webhook` (admins): add the project's webhook now. Says what's
/// missing when VisualCI can't.
pub async fn add(
    Authenticated(user): Authenticated<User>,
    Params((org, slug)): Params<(String, String)>,
) -> laravel::Result<Json<Value>> {
    let project = admins_project(&user, &org, &slug, "add the project's webhook").await?;
    let added = add_webhook(&project).await?;
    if !added && project.forge_webhook_at.is_none() {
        return Err(laravel::abort_with(
            400,
            "VisualCI can't add webhooks to this project: make @visualci (on your own GitLab, the access token) a \
             Maintainer, or add the webhook yourself with the URL and secret token shown",
        ));
    }
    let project = Project::find_or_fail(project.id).await?;
    Ok(Json(json!({ "webhook_added": added, "gitlab_webhook": webhook_json(&project, true) })))
}

/// One delivery (`X-Gitlab-Event`) as a [`ForgeEvent`]. Checking `X-Gitlab-Token` is the caller's: each project's hook
/// has its own secret.
///
/// # Errors
/// A merged merge request without its branches or merge commit.
pub fn read_event(kind: &str, event: &Value) -> Result<ForgeEvent, String> {
    let project = || {
        let id = event["project"]["id"].as_i64().map(|i| i.to_string());
        event["project"]["web_url"].as_str().and_then(Repository::parse_gitlab).map(|r| r.with_id(id))
    };
    // A fork's branch is named `<fork path>:<branch>` (the CLI names it so too): a fork's `feature` is never the
    // project's own `feature`, whose approvals a merge would otherwise carry over
    let head_of = |mr: &Value| {
        mr["source_branch"].as_str().map(|head| match mr["source"]["path_with_namespace"].as_str() {
            Some(fork) if mr["source_project_id"] != mr["target_project_id"] => format!("{fork}:{head}"),
            _ => head.to_string(),
        })
    };
    let mr = &event["object_attributes"];
    Ok(match (kind, mr["action"].as_str()) {
        ("Merge Request Hook", Some("merge")) => {
            // A squash merge's commit is the squash commit; otherwise the merge commit (or, fast-forwarded, the head)
            let merge = [&mr["merge_commit_sha"], &mr["squash_commit_sha"], &mr["last_commit"]["id"]]
                .into_iter()
                .find_map(|v| v.as_str().filter(|s| !s.is_empty()));
            let (Some(repository), Some(head), Some(base), Some(merge)) =
                (project(), head_of(mr), mr["target_branch"].as_str(), merge)
            else {
                return Err("a merged merge request without its branches or merge commit".into());
            };
            ForgeEvent::Merged { repository, head, base: base.to_string(), merge_commit: merge.to_string() }
        }
        ("Merge Request Hook", Some(action @ ("close" | "reopen"))) => match (project(), head_of(mr)) {
            (Some(repository), Some(branch)) if action == "close" => {
                ForgeEvent::Closed { repository, branch, why: "pull_request" }
            }
            (Some(repository), Some(branch)) => ForgeEvent::Reopened { repository, branch },
            _ => ForgeEvent::Ignored,
        },
        // A branch deleted: a push whose new commit is all zeros
        ("Push Hook", _) if event["after"].as_str().is_some_and(|a| !a.is_empty() && a.bytes().all(|b| b == b'0')) => {
            match (project(), event["ref"].as_str().and_then(|r| r.strip_prefix("refs/heads/"))) {
                (Some(repository), Some(branch)) => {
                    ForgeEvent::Closed { repository, branch: branch.to_string(), why: "branch_deleted" }
                }
                _ => ForgeEvent::Ignored,
            }
        }
        _ => ForgeEvent::Ignored,
    })
}

/// Whether a delivery's `X-Gitlab-Token` is the hook's secret, compared in constant time.
#[must_use]
pub fn token_matches(secret: &str, header: &str) -> bool {
    let (a, b) = (secret.as_bytes(), header.as_bytes());
    !a.is_empty() && a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `POST /webhooks/gitlab/{project}`: a project hook's delivery, checked against that project's secret and the
/// repository it links, and acted on for that project only. A project may be on a self-managed instance, so this
/// doesn't need VisualCI's own GitLab configured. Group hooks (membership) name no project, and are left to the hourly
/// sync.
pub async fn delivery(
    Params(pid): Params<String>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> laravel::Result<Json<Value>> {
    let refused = || laravel::abort_with(401, "not this project's hook");
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let (kind, token) = (header("x-gitlab-event"), header("x-gitlab-token"));
    let pid = laravel::str::Uuid::parse_str(&pid).map_err(|_| refused())?;
    let pid_text = pid.to_string();
    let project: Project =
        db::query!("SELECT * FROM projects WHERE pid = {pid_text}::uuid").select_one_as().await?.ok_or_else(refused)?;
    let secret = crate::secrets::webhook_secret(&project.pid).ok_or_else(refused)?;
    if !token_matches(&secret, &token) {
        return Err(refused());
    }
    let event: Value = serde_json::from_slice(&body).map_err(|e| laravel::abort_with(400, e.to_string()))?;
    let named = event["project"]["web_url"].as_str().and_then(Repository::parse_gitlab);
    let linked = project.repository_url.as_deref().and_then(Repository::parse_gitlab);
    let (Some(repository), Some(linked)) = (named, linked) else { return Err(refused()) };
    if !repository.url.eq_ignore_ascii_case(&linked.url) || access(&project).await?.is_none() {
        return Err(refused());
    }
    let id = project.id;
    db::query!("UPDATE projects SET forge_webhook_at = now() WHERE id = {id}").update().await?;
    let outcome = match read_event(&kind, &event).map_err(|e| laravel::abort_with(400, e))? {
        ForgeEvent::Merged { head, base, merge_commit, .. } => {
            PullRequestMerged { project_id: id, head, base, merge_commit }.dispatch().await?;
            json!({ "dispatched": 1 })
        }
        ForgeEvent::Closed { branch, why, .. } => {
            BranchClosed { project_id: id, branch, why: why.to_string() }.dispatch().await?;
            json!({ "dispatched": 1 })
        }
        ForgeEvent::Reopened { branch, .. } => {
            BranchReopened { project_id: id, branch }.dispatch().await?;
            json!({ "dispatched": 1 })
        }
        _ => json!({ "ignored": true }),
    };
    tracing::info!(forge = "gitlab", kind, repo = repository.path, project_id = id, outcome = %outcome, "webhook");
    Ok(Json(outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_tokens_exactly() {
        assert!(token_matches("vciwh_abc", "vciwh_abc"));
        assert!(!token_matches("vciwh_abc", "vciwh_abd"));
        assert!(!token_matches("vciwh_abc", "vciwh_ab"));
        assert!(!token_matches("", ""), "no secret matches nothing");
    }

    #[test]
    fn reads_merges_closes_and_deleted_branches() {
        let project = json!({ "id": 5, "web_url": "https://gitlab.com/acme/web" });
        let merged = json!({ "project": project, "object_attributes": {
            "action": "merge", "source_branch": "feature", "target_branch": "main",
            "merge_commit_sha": "m1", "source_project_id": 5, "target_project_id": 5 } });
        let ForgeEvent::Merged { head, base, merge_commit, repository } =
            read_event("Merge Request Hook", &merged).unwrap()
        else {
            panic!("a merge")
        };
        assert_eq!((head.as_str(), base.as_str(), merge_commit.as_str()), ("feature", "main", "m1"));
        assert_eq!(repository.id.as_deref(), Some("5"));

        let fork = json!({ "project": project, "object_attributes": {
            "action": "merge", "source_branch": "feature", "target_branch": "main", "squash_commit_sha": "s1",
            "source_project_id": 9, "target_project_id": 5, "source": { "path_with_namespace": "ada/web" } } });
        let ForgeEvent::Merged { head, merge_commit, .. } = read_event("Merge Request Hook", &fork).unwrap() else {
            panic!("a merge")
        };
        assert_eq!((head.as_str(), merge_commit.as_str()), ("ada/web:feature", "s1"), "a fork's branch is its own");

        let closed = json!({ "project": project, "object_attributes": { "action": "close", "source_branch": "f" } });
        assert!(matches!(
            read_event("Merge Request Hook", &closed).unwrap(),
            ForgeEvent::Closed { why: "pull_request", .. }
        ));
        let deleted =
            json!({ "project": project, "ref": "refs/heads/f", "after": "0000000000000000000000000000000000000000" });
        assert!(matches!(read_event("Push Hook", &deleted).unwrap(), ForgeEvent::Closed { why: "branch_deleted", .. }));
        let pushed = json!({ "project": project, "ref": "refs/heads/f", "after": "abc" });
        assert_eq!(read_event("Push Hook", &pushed).unwrap(), ForgeEvent::Ignored);
        let incomplete = json!({ "project": project, "object_attributes": { "action": "merge" } });
        assert!(read_event("Merge Request Hook", &incomplete).is_err());
    }
}
