//! Posting to a linked project's forge (sc-8900, the forge side), ported from today's server: a build's check (a
//! GitHub check run, a GitLab commit status) and VisualCI's comment on a pull request (an issue comment, a merge
//! request note). The jobs that decide what to post are `forge::checks` and `forge::pr_comment`.

use laravel::http::client;
use serde_json::{Value, json};

use super::github_app;
use super::outbound::{self, Reply};
use super::{ForgeKind, Repository};
use crate::config::GithubApp;
use crate::models::Project;

fn github() -> String {
    super::github_api()
}

/// A check on a pull request's commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub head_sha: String,
    /// `queued`, `in_progress` or `completed`.
    pub status: String,
    /// With `completed`: `success`, `failure`, `neutral`, `timed_out` or `action_required`.
    pub conclusion: Option<String>,
    pub details_url: String,
    pub title: String,
    pub summary: String,
}

/// Where a linked project's posts go, with the credentials to post them.
pub enum Target {
    /// The GitHub App, through the installation on the repository.
    Github { app: GithubApp, installation: String },
    /// A GitLab: VisualCI's own, as its bot, or an organization's instance, with the project's access token.
    Gitlab { base: String, token: String },
    /// A Forgejo: VisualCI's own (Codeberg), as its bot, or an organization's, with the token of its user for VisualCI.
    Forgejo { base: String, token: String },
}

/// The forge a linked project posts to, and its repository. `None` when the project isn't linked, or its forge
/// isn't set up on this server.
///
/// # Errors
/// On a database error.
pub async fn target(project: &Project) -> laravel::Result<Option<(Target, Repository)>> {
    if project.forge.as_deref() == Some(ForgeKind::Gitlab.as_str()) {
        return Ok(gitlab_target(project));
    }
    if project.forge.as_deref() == Some(ForgeKind::Forgejo.as_str()) {
        let access = super::forgejo_access::access(project);
        return Ok(access.map(|a| (Target::Forgejo { base: a.base, token: a.token }, a.repository)));
    }
    let Some(repository) = project.repository_url.as_deref().and_then(Repository::parse) else { return Ok(None) };
    let config = laravel::config();
    let (Some(installation), Some(app)) = (project.forge_installation.clone(), config.get::<GithubApp>().cloned())
    else {
        return Ok(None);
    };
    if repository.forge != ForgeKind::Github || !github_app::configured(&app) {
        return Ok(None);
    }
    Ok(Some((Target::Github { app, installation }, repository.with_id(project.repository_id.clone()))))
}

/// A GitLab project's target: VisualCI's own GitLab as its bot, or an organization's GitLab with the project's own
/// token (`gitlab_access`).
fn gitlab_target(project: &Project) -> Option<(Target, Repository)> {
    let access = super::gitlab_access::access(project)?;
    Some((Target::Gitlab { base: access.base, token: access.token }, access.repository))
}

fn err(what: &str, status: u16, body: &str) -> laravel::Error {
    Refused { what: what.to_string(), status, body: body.chars().take(300).collect() }.into()
}

/// The forge answered a post with an error status (other than its rate limit: [`RateLimited`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub what: String,
    pub status: u16,
    /// The start of the forge's answer.
    pub body: String,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: HTTP {}: {}", self.what, self.status, self.body)
    }
}

impl std::error::Error for Refused {}

/// The forge's rate limit was reached: try again after `retry_in` (the jobs release themselves for that long, rather
/// than taking it for missing permission).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimited {
    pub what: String,
    pub retry_in: std::time::Duration,
}

impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: rate limited, trying again in {} seconds", self.what, self.retry_in.as_secs())
    }
}

impl std::error::Error for RateLimited {}

/// How long a rate-limited answer says to wait: a 429, or a 403 that GitHub sends for its primary limit
/// (`x-ratelimit-remaining: 0`) or secondary one (the body says so). From `retry-after`, else
/// `x-ratelimit-reset`, else a minute; between a second and an hour.
#[must_use]
pub fn rate_limit_wait(reply: &Reply) -> Option<std::time::Duration> {
    let limited = reply.status == 429
        || (reply.status == 403
            && (reply.header("x-ratelimit-remaining") == Some("0")
                || reply.body.to_ascii_lowercase().contains("rate limit")));
    if !limited {
        return None;
    }
    let now = laravel::now().timestamp().as_second();
    let secs = reply
        .header("retry-after")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .or_else(|| reply.header("x-ratelimit-reset").and_then(|v| v.trim().parse::<i64>().ok()).map(|t| t - now))
        .unwrap_or(60)
        .clamp(1, 3600);
    Some(std::time::Duration::from_secs(secs.unsigned_abs()))
}

/// The error for a refused request: [`RateLimited`] when it was the rate limit.
fn refused(what: &str, reply: &Reply) -> laravel::Error {
    match rate_limit_wait(reply) {
        Some(retry_in) => RateLimited { what: what.to_string(), retry_in }.into(),
        None => err(what, reply.status, &reply.body),
    }
}

/// A project ID in GitLab's API: its path, URL-encoded.
fn gitlab_project(path: &str) -> String {
    url::form_urlencoded::byte_serialize(path.as_bytes()).collect()
}

/// A check as a GitLab commit status: `pending`, `running`, `success`, `failed` (or `canceled`). A neutral result
/// (local, superseded) passes: it shouldn't block a merge. GitLab has no `timed_out`: a build that timed out is
/// `failed`, its title saying it timed out.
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

/// A check as a Forgejo commit status: `pending` (Forgejo has no "running"), `success`, `failure`, or `error` for a
/// cancelled build. A neutral result passes, as on GitLab.
#[must_use]
pub fn forgejo_state(check: &Check) -> &'static str {
    match (check.status.as_str(), check.conclusion.as_deref()) {
        ("completed", Some("success" | "neutral")) => "success",
        ("completed", Some("cancelled" | "canceled")) => "error",
        ("completed", _) => "failure",
        _ => "pending",
    }
}

/// A check as GitHub's check-run body. `conclusion` is there only when there is one: GitHub refuses `null` ("nil is
/// not a string", a 422), so a check waiting for review (in progress, no conclusion) leaves it out. (3 Dec 2026: every
/// build waiting for review got no check, so pull requests waited for a VisualCI check that never came.)
#[must_use]
pub fn github_check_run(check: &Check) -> Value {
    let mut body = json!({
        "name": check.name, "head_sha": check.head_sha, "status": check.status, "details_url": check.details_url,
        "output": { "title": check.title, "summary": check.summary },
    });
    if let Some(conclusion) = &check.conclusion {
        body["conclusion"] = json!(conclusion);
    }
    body
}

/// The App's own check run of this name on the commit that no build has saved (`taken`), when there is one: a check
/// run GitHub created whose ID wasn't saved (a timeout after GitHub answered, a crash, a rollback) is edited, not posted
/// again beside it, where the stale one could stay pending and block a required check. Another build's run on the same
/// commit (a re-run, a push and its pull request) stays that build's. One call, made only when no ID is saved; a failed
/// lookup posts as before, except at the rate limit, which waits like the post would.
async fn github_check_run_named(
    app: &GithubApp,
    token: &str,
    repo: &str,
    check: &Check,
    taken: &[String],
) -> laravel::Result<Option<String>> {
    let Some(app_id) = app.app_id.as_deref() else { return Ok(None) };
    let name: String = url::form_urlencoded::byte_serialize(check.name.as_bytes()).collect();
    let url = format!(
        "{}{repo}/commits/{}/check-runs?check_name={name}&app_id={app_id}&filter=all",
        github(),
        check.head_sha
    );
    let request =
        client::get(url).token(token).header("accept", "application/vnd.github+json").header("user-agent", "visualci");
    let reply = match outbound::exchange(request, &github()).await {
        Ok(reply) if reply.successful() => reply,
        Ok(reply) if rate_limit_wait(&reply).is_some() => return Err(refused("GitHub check runs", &reply)),
        Ok(reply) => {
            tracing::warn!(repo, status = reply.status, "looking up a check run by name");
            return Ok(None);
        }
        Err(e) => {
            tracing::warn!(repo, error = %e, "looking up a check run by name");
            return Ok(None);
        }
    };
    let Ok(runs) = serde_json::from_str::<Value>(&reply.body) else { return Ok(None) };
    Ok(runs["check_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|run| run["name"] == check.name.as_str() && run["head_sha"] == check.head_sha.as_str())
        .filter_map(|run| run["id"].as_i64())
        .filter(|id| !taken.contains(&id.to_string()))
        .max()
        .map(|id| id.to_string()))
}

/// Create or update a check on a commit; returns its ID for the next update. With no `existing` ID, GitHub's run of
/// that name on the commit that no build has saved (`taken`, its other builds' IDs) is edited when there is one (GitLab keeps one status per name and
/// commit, so its "ID" is the status's name). GitHub's repository is addressed by its ID when known
/// ([`Repository::github_api_path`]), so a renamed repository or organization still gets its checks.
///
/// # Errors
/// When the forge refuses it.
pub async fn report_check(
    target: &Target,
    repository: &Repository,
    existing: Option<&str>,
    taken: &[String],
    check: &Check,
) -> laravel::Result<String> {
    let path = &repository.path;
    match target {
        Target::Github { app, installation } => {
            let token = github_app::installation_token(app, installation).await?;
            let repo = repository.github_api_path();
            let existing = match existing {
                Some(id) => Some(id.to_string()),
                None => github_check_run_named(app, &token, &repo, check, taken).await?,
            };
            let request = match existing {
                Some(id) => client::patch(format!("{}{repo}/check-runs/{id}", github())),
                None => client::post(format!("{}{repo}/check-runs", github())),
            };
            let request =
                request.token(&token).header("accept", "application/vnd.github+json").header("user-agent", "visualci");
            let request = request.json(github_check_run(check));
            let reply = outbound::exchange(request, &github()).await?;
            if reply.status == 401 {
                github_app::token_refused(&token).await;
            }
            if !reply.successful() {
                return Err(refused("GitHub check run", &reply));
            }
            let created: Value =
                serde_json::from_str(&reply.body).map_err(|e| laravel::Error::msg(format!("GitHub check run: {e}")))?;
            created["id"]
                .as_i64()
                .map(|i| i.to_string())
                .ok_or_else(|| laravel::Error::msg("a check run without an id"))
        }
        Target::Gitlab { base, token } => {
            let description: String = check.title.chars().take(255).collect();
            let request =
                client::post(format!("{base}/api/v4/projects/{}/statuses/{}", gitlab_project(path), check.head_sha))
                    .token(token)
                    .json(json!({
                        "state": status_state(check), "name": check.name,
                        "target_url": check.details_url, "description": description,
                    }));
            let reply = outbound::exchange(request, base).await?;
            // Setting the state a status already has is refused ("Cannot transition status via :run from :running")
            if reply.status == 400 && reply.body.contains("Cannot transition status") {
                return Ok(check.name.clone());
            }
            if !reply.successful() {
                return Err(refused("GitLab commit status", &reply));
            }
            Ok(check.name.clone())
        }
        // Forgejo shows the newest status of each context: posting again is how it changes
        Target::Forgejo { base, token } => {
            let description: String = check.title.chars().take(255).collect();
            let request = client::post(format!("{base}/api/v1/repos/{path}/statuses/{}", check.head_sha))
                .token(token)
                .json(json!({
                    "state": forgejo_state(check), "context": check.name,
                    "target_url": check.details_url, "description": description,
                }));
            let reply = outbound::exchange(request, base).await?;
            if !reply.successful() {
                return Err(refused("Forgejo commit status", &reply));
            }
            Ok(check.name.clone())
        }
    }
}

/// Create or edit VisualCI's comment on a pull request (`existing` is the one it made before; one someone deleted is
/// made again). Returns the comment's ID. On GitHub, by the repository's ID when known, as [`report_check`].
///
/// # Errors
/// When the forge refuses it.
pub async fn upsert_comment(
    target: &Target,
    repository: &Repository,
    pr_number: i32,
    existing: Option<&str>,
    body: &str,
) -> laravel::Result<String> {
    let path = &repository.path;
    let (token, comments, one, what) = match target {
        Target::Github { app, installation } => (
            github_app::installation_token(app, installation).await?,
            format!("{}{}/issues/{pr_number}/comments", github(), repository.github_api_path()),
            format!("{}{}/issues/comments", github(), repository.github_api_path()),
            "GitHub PR comment",
        ),
        Target::Gitlab { base, token } => {
            let notes = format!("{base}/api/v4/projects/{}/merge_requests/{pr_number}/notes", gitlab_project(path));
            (token.clone(), notes.clone(), notes, "GitLab MR note")
        }
        Target::Forgejo { base, token } => (
            token.clone(),
            format!("{base}/api/v1/repos/{path}/issues/{pr_number}/comments"),
            format!("{base}/api/v1/repos/{path}/issues/comments"),
            "Forgejo PR comment",
        ),
    };
    let (github, base) = match target {
        Target::Github { .. } => (true, github()),
        Target::Gitlab { base, .. } | Target::Forgejo { base, .. } => (false, base.clone()),
    };
    // Forgejo lists a pull request's comments whole, without pages
    let paged = !matches!(target, Target::Forgejo { .. });
    let send = async |request: client::PendingRequest, body: Option<&str>| {
        let request = request.token(&token);
        let request = match body {
            Some(body) => request.json(json!({ "body": body })),
            None => request.accept_json(),
        };
        let request = if github {
            request.header("accept", "application/vnd.github+json").header("user-agent", "visualci")
        } else {
            request
        };
        let reply = outbound::exchange(request, &base).await?;
        if github && reply.status == 401 {
            github_app::token_refused(&token).await;
        }
        Ok::<_, laravel::Error>(reply)
    };
    // No comment remembered (the first post, or one whose row wasn't saved after the forge took it): look for
    // VisualCI's own on the pull request before posting, so a retry edits it instead of posting a second
    let existing = match existing {
        Some(id) => Some(id.to_string()),
        None => {
            let mut found = None;
            for page in 1..=10 {
                let reply = send(client::get(format!("{comments}?per_page=100&page={page}")), None).await?;
                if !reply.successful() {
                    return Err(refused(what, &reply));
                }
                let list: Vec<Value> = serde_json::from_str(&reply.body).unwrap_or_default();
                found = list.iter().find(|c| ours(c, github)).and_then(|c| c["id"].as_i64()).map(|i| i.to_string());
                if found.is_some() || list.len() < 100 || !paged {
                    break;
                }
            }
            found
        }
    };
    if let Some(id) = existing {
        let edit = match target {
            Target::Gitlab { .. } => client::put(format!("{one}/{id}")),
            _ => client::patch(format!("{one}/{id}")),
        };
        let reply = send(edit, Some(body)).await?;
        if reply.successful() {
            return Ok(id);
        }
        if reply.status != 404 {
            return Err(refused(what, &reply));
        }
    }
    let reply = send(client::post(comments), Some(body)).await?;
    if !reply.successful() {
        return Err(refused(what, &reply));
    }
    let created: Value = serde_json::from_str(&reply.body).map_err(|e| laravel::Error::msg(format!("{what}: {e}")))?;
    created["id"].as_i64().map(|i| i.to_string()).ok_or_else(|| laravel::Error::msg(format!("a {what} without an id")))
}

/// Whether a build was sent from outside CI: the CLI records the user and machine there, and the CI provider in CI.
fn sent_from_a_machine(info: &Value) -> bool {
    info.get("machine").is_some() && info.get("provider").is_none_or(Value::is_null)
}

/// Whether a comment on a pull request is VisualCI's: it starts with the marker, and on GitHub a bot (the App)
/// wrote it, so a person quoting the marker isn't taken for it.
fn ours(comment: &Value, github: bool) -> bool {
    let marked = comment["body"].as_str().is_some_and(|b| b.starts_with(visualci_report::comment::MARKER));
    marked && (!github || comment["user"]["type"] == "Bot") && comment["system"] != true
}

/// A build's state, review or snapshots changed: its check, and its pull request's comment when it has one, are
/// posted again (debounced, so a burst of changes is one post each). Only CI builds of linked projects post, and not
/// a CI-mode build sent from someone's machine (`visualci publish` from a laptop: the CLI records the machine there):
/// its commit may never have been pushed, and nothing waits on a check for it.
#[laravel::event::listener]
pub async fn post_to_the_forge(event: laravel::event::Event<crate::events::BuildChanged>) -> laravel::Result<()> {
    let Some(build) = crate::models::Build::find(event.build_id).await? else { return Ok(()) };
    if build.mode != "ci" || sent_from_a_machine(&build.environment_info) {
        return Ok(());
    }
    let project = Project::find_or_fail(build.project_id).await?;
    if target(&project).await?.is_none() {
        return Ok(());
    }
    super::checks::ReportCheck { build_id: build.id }.dispatch().await?;
    // A merge queue entry's build has no pull request of its own: it posts to the one its branch was made for
    if build.pr_number.is_some() || crate::domain::merge_queue::queued_pr(&build.branch).is_some() {
        super::pr_comment::PostPrComment { build_id: build.id }.dispatch().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_sent_from_a_laptop_posts_no_check() {
        assert!(sent_from_a_machine(&json!({ "user": "ana", "machine": "mbp", "dirty": false })));
        assert!(!sent_from_a_machine(&json!({ "provider": "github", "job_url": null, "repository_url": null })));
        assert!(!sent_from_a_machine(&json!({ "provider": "github", "machine": "runner-1" })));
        assert!(!sent_from_a_machine(&json!(null)), "MCP and API builds without details post as before");
    }
}
