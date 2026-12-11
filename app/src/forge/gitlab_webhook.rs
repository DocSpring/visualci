//! A GitLab project's webhook, `POST /webhooks/gitlab/{project}` on the API host (sc-11967). GitLab has no app
//! installations, so each linked project has a hook of its own, with a secret of its own ([`secret`]) that GitLab
//! sends back as `X-Gitlab-Token`. A delivery is read into the domain's forge events, the same ones GitHub's webhook
//! dispatches (`forge::events`), for that one project:
//!
//! - a merged merge request carries its approvals to the target branch (`PullRequestMerged`): its merge commit, or its
//!   squash commit when it merged without one, or, for a fast-forward merge (neither), the commit GitLab's API says it
//!   merged as (`merged_commit_sha`: a rebase on merge makes new commits), else its last commit;
//! - a closed or reopened merge request closes or reopens its branch's builds (`BranchClosed`, `BranchReopened`);
//! - a push that deletes a branch closes that branch's builds.
//!
//! Only deliveries about the linked repository count, each once. A merge request from a fork is ignored: its branch name could be the project's own branch of the same name. Project
//! renames and transfers aren't sent to project hooks; the hourly sync follows them. Every event is safe to receive
//! twice, and any verified delivery (GitLab's "Test" button included) records that the hook works.

use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::events::{BranchClosed, BranchReopened, PullRequestMerged};
use super::webhook_senders::{Forge, Sender};
use crate::models::Project;

/// What one delivery means for its project.
#[derive(Debug, PartialEq, Eq)]
pub enum GitlabEvent {
    Merged {
        head: String,
        base: String,
        merge_commit: String,
        head_sha: Option<String>,
    },
    /// Merged by fast-forward: the delivery names no merge or squash commit, so the API is asked (merge request `iid`).
    FastForwarded {
        head: String,
        base: String,
        head_sha: String,
        iid: i64,
    },
    Closed {
        branch: String,
        why: &'static str,
    },
    Reopened {
        branch: String,
    },
    Ignored(&'static str),
}

/// One delivery (`X-Gitlab-Event` and its body) as a [`GitlabEvent`].
#[must_use]
pub fn read_event(kind: &str, event: &Value) -> GitlabEvent {
    match kind {
        "Merge Request Hook" => merge_request(event),
        "Push Hook" => {
            let deleted = event["after"].as_str().is_some_and(|a| !a.is_empty() && a.bytes().all(|b| b == b'0'));
            match event["ref"].as_str().and_then(|r| r.strip_prefix("refs/heads/")) {
                Some(branch) if deleted => GitlabEvent::Closed { branch: branch.to_string(), why: "branch_deleted" },
                _ => GitlabEvent::Ignored("a push"),
            }
        }
        _ => GitlabEvent::Ignored("not an event VisualCI uses"),
    }
}

fn merge_request(event: &Value) -> GitlabEvent {
    let mr = &event["object_attributes"];
    let (source, target) = (mr["source_project_id"].as_i64(), mr["target_project_id"].as_i64());
    if source.is_none() || source != target {
        return GitlabEvent::Ignored("a merge request from a fork");
    }
    let Some(branch) = mr["source_branch"].as_str().filter(|b| !b.is_empty()) else {
        return GitlabEvent::Ignored("a merge request without its branch");
    };
    match mr["action"].as_str().unwrap_or_default() {
        "merge" => {
            let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
            let (base, head_sha) = (text(&mr["target_branch"]), text(&mr["last_commit"]["id"]));
            let Some(base) = base else {
                return GitlabEvent::Ignored("a merged merge request without its target branch");
            };
            let head = branch.to_string();
            match (
                text(&mr["merge_commit_sha"]).or_else(|| text(&mr["squash_commit_sha"])),
                head_sha,
                mr["iid"].as_i64(),
            ) {
                (Some(merge_commit), head_sha, _) => GitlabEvent::Merged { head, base, merge_commit, head_sha },
                (None, Some(head_sha), Some(iid)) => GitlabEvent::FastForwarded { head, base, head_sha, iid },
                _ => GitlabEvent::Ignored("a merged merge request without its commits"),
            }
        }
        "close" => GitlabEvent::Closed { branch: branch.to_string(), why: "pull_request" },
        "reopen" => GitlabEvent::Reopened { branch: branch.to_string() },
        _ => GitlabEvent::Ignored("a merge request opened or updated"),
    }
}

/// Whether two secrets are the same, in time that doesn't depend on where they differ.
#[must_use]
pub fn same_secret(expected: &str, given: &str) -> bool {
    let (a, b) = (Sha256::digest(expected.as_bytes()), Sha256::digest(given.as_bytes()));
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The project's webhook secret, made (and sealed) the first time it's needed.
///
/// # Errors
/// On a database or encryption error.
pub async fn secret(project: &Project) -> laravel::Result<String> {
    let id = project.id;
    let sealed: Option<String> =
        db::query!("SELECT gitlab_webhook_secret_enc FROM projects WHERE id = {id}").scalar().await?.flatten();
    match sealed.as_deref().map(laravel::crypt::decrypt_string) {
        Some(Ok(secret)) => return Ok(secret),
        // Sealed with an app key that's gone (rotated without keeping the old one): a new secret, and the hook GitLab
        // has is refused until it's set up again
        Some(Err(e)) => {
            tracing::warn!(project_id = id, error = %e, "a GitLab webhook secret no longer opens: making a new one");
            // Only the secret that failed (another request may have replaced it already), and the hook isn't shown as
            // working any more: GitLab's deliveries carry the old one until it's set up again
            let failed = sealed.clone().unwrap_or_default();
            db::query!(
                "UPDATE projects SET gitlab_webhook_secret_enc = NULL, forge_webhook_at = NULL \
                 WHERE id = {id} AND gitlab_webhook_secret_enc = {failed}"
            )
            .update()
            .await?;
        }
        None => {}
    }
    let made =
        laravel::crypt::encrypt_string(&laravel::str::random(40)).map_err(|e| laravel::Error::msg(e.to_string()))?;
    // Two requests at once keep the first one's
    db::query!(
        "UPDATE projects SET gitlab_webhook_secret_enc = {made} WHERE id = {id} AND gitlab_webhook_secret_enc IS NULL"
    )
    .update()
    .await?;
    let sealed: Option<String> =
        db::query!("SELECT gitlab_webhook_secret_enc FROM projects WHERE id = {id}").scalar().await?.flatten();
    laravel::crypt::decrypt_string(&sealed.unwrap_or(made)).map_err(|e| laravel::Error::msg(e.to_string()))
}

/// The project's webhook URL, on the API host.
#[must_use]
pub fn url(project: &Project) -> String {
    format!("{}/webhooks/gitlab/{}", crate::http::ui::projects::api_url(), project.pid)
}

/// Whether a delivery is about the project's linked repository: GitLab's project ID when the link has one, else its
/// path. A hook set up on another GitLab project, even with this project's secret, acts on nothing here.
#[must_use]
pub fn about_linked_repository(project: &Project, event: &Value) -> bool {
    let sent = &event["project"];
    if let Some(linked) = project.repository_id.as_deref() {
        return sent["id"].as_i64().is_some_and(|id| id.to_string() == linked);
    }
    let path = project.repository_url.as_deref().and_then(super::Repository::parse_gitlab).map(|r| r.path);
    path.is_some_and(|p| sent["path_with_namespace"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(&p)))
}

/// The answer to any delivery that isn't verified: the same 401 whether the project exists, is linked to GitLab or
/// has a secret yet, so the endpoint says nothing about which projects there are.
fn refused() -> laravel::Error {
    laravel::abort_with(401, "unknown project or wrong X-Gitlab-Token")
}

/// GitLab's merge request and push hooks are small: a delivery is at most this.
pub const MAX_BODY: usize = 2 * 1024 * 1024;

/// The most GitLab delivery bytes one process reads at once, in megabytes: a budget of GitLab's own, taken only once a
/// delivery's secret has matched, so callers that haven't shown a secret (GitHub's route admits anyone with a
/// well-formed signature header into its budgets) can't keep GitLab's deliveries waiting.
pub const BODY_BUDGET_MB: usize = 16;

/// How long a fast-forward's merged commit is asked for before the delivery goes on with its last commit: well inside
/// the ~10 s GitLab waits for an answer.
pub const MERGED_COMMIT_SECONDS: u64 = 4;

/// How many of one project's deliveries are read at once: with [`MAX_BODY`] each, at most 4 MB of the budget, so one
/// project (anyone who links a GitLab project reads its secret) can't keep other projects' deliveries waiting.
pub const READS_PER_PROJECT: usize = 2;

/// How long a delivery waits for its project's place before it's answered busy: GitLab doesn't retry a 503, so a real
/// delivery behind a burst waits its turn, within the ~10 s GitLab gives it.
pub const PLACE_WAIT_SECONDS: u64 = 3;

/// A project's place among the deliveries being read, given back when it's dropped.
pub struct Reading(i64);

impl Reading {
    /// A place for one of the project's deliveries, waiting up to [`PLACE_WAIT_SECONDS`] for one to be given back.
    async fn wait_for(project_id: i64) -> Option<Self> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(PLACE_WAIT_SECONDS);
        loop {
            // Listening before trying, so a place given back in between isn't missed
            let freed = given_back().notified();
            if let Some(place) = Self::take(project_id) {
                return Some(place);
            }
            if tokio::time::timeout_at(deadline, freed).await.is_err() {
                return None;
            }
        }
    }

    fn take(project_id: i64) -> Option<Self> {
        let mut reading = reading().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = reading.entry(project_id).or_default();
        if *n >= READS_PER_PROJECT {
            return None;
        }
        *n += 1;
        Some(Self(project_id))
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        let mut reading = reading().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(n) = reading.get_mut(&self.0) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                reading.remove(&self.0);
            }
        }
        drop(reading);
        given_back().notify_waiters();
    }
}

fn given_back() -> &'static tokio::sync::Notify {
    static GIVEN_BACK: std::sync::OnceLock<tokio::sync::Notify> = std::sync::OnceLock::new();
    GIVEN_BACK.get_or_init(tokio::sync::Notify::new)
}

fn reading() -> &'static std::sync::Mutex<std::collections::HashMap<i64, usize>> {
    static READING: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<i64, usize>>> =
        std::sync::OnceLock::new();
    READING.get_or_init(Default::default)
}

/// What a delivery being read holds: its project's place and its share of the budget, until it's dropped.
pub struct Held {
    _place: Reading,
    _body: super::webhook_body::Held,
}

/// A delivery's body for `project_id`: at most [`MAX_BODY`] as it arrives, within GitLab's budget and the project's
/// share of it. Held until the returned permits and place are dropped.
///
/// # Errors
/// Too large, too slow, or busy (the project's share stayed full for [`PLACE_WAIT_SECONDS`], or the budget is full).
pub async fn read_delivery(
    project_id: i64,
    body: axum::body::Body,
    declared: Option<usize>,
) -> Result<(Vec<u8>, Held), &'static str> {
    use super::webhook_body::BodyError;
    let place = Reading::wait_for(project_id).await.ok_or("busy")?;
    match super::webhook_body::read_body_in(body, declared, body_budget(), None, MAX_BODY).await {
        Ok((body, held)) => Ok((body, Held { _place: place, _body: held })),
        Err(BodyError::TooLarge) => Err("too large"),
        Err(BodyError::TooSlow) => Err("too slow"),
        Err(BodyError::Busy) => Err("busy"),
    }
}

/// The project a delivery's path names, if it's linked to `forge`, and its webhook secret; else `refused`, the same
/// answer whether the project exists, is linked elsewhere or has no secret yet.
///
/// # Errors
/// That refusal, or the database's error.
pub(crate) async fn hooked_project(
    pid: &str,
    forge: &str,
    refused: fn() -> laravel::Error,
) -> laravel::Result<(Project, String)> {
    let Ok(pid) = pid.parse::<laravel::str::Uuid>() else { return Err(refused()) };
    let project = Project::query().filter(Project::pid.eq(pid)).first().await?;
    let Some(project) = project.filter(|p| p.forge.as_deref() == Some(forge) && p.deleted_at.is_none()) else {
        return Err(refused());
    };
    let id = project.id;
    let sealed: Option<String> =
        db::query!("SELECT gitlab_webhook_secret_enc FROM projects WHERE id = {id}").scalar().await?.flatten();
    let Some(secret) = sealed.and_then(|s| laravel::crypt::decrypt_string(&s).ok()) else { return Err(refused()) };
    Ok((project, secret))
}

/// A delivery's payload ([`read_delivery`]), once `verified` accepts its bytes (`refused` otherwise). Its share of the
/// budget and the project's place go back before any database call, so a delivery waiting for the place never waits
/// on the database; then the project records that a delivery arrived.
///
/// # Errors
/// 413, 408 or 503 as [`read_delivery`] fails, `refused` when `verified` refuses, 400 when it isn't JSON.
pub(crate) async fn read_payload(
    project_id: i64,
    body: axum::body::Body,
    declared: Option<usize>,
    forge: &str,
    (verified, refused): (impl FnOnce(&[u8]) -> bool, fn() -> laravel::Error),
) -> laravel::Result<Value> {
    let too_large = || laravel::abort_with(413, format!("a {forge} delivery is at most 2 MB"));
    if declared.is_some_and(|n| n > MAX_BODY) {
        return Err(too_large());
    }
    let (body, permits) = match read_delivery(project_id, body, declared).await {
        Ok(read) => read,
        Err("too large") => return Err(too_large()),
        Err("too slow") => return Err(laravel::abort_with(408, "the delivery's body arrived too slowly")),
        Err(_) => return Err(laravel::abort_with(503, "busy: try again shortly")),
    };
    if !verified(&body) {
        return Err(refused());
    }
    let event = serde_json::from_slice::<Value>(&body);
    drop((body, permits));
    db::query!("UPDATE projects SET forge_webhook_at = now() WHERE id = {project_id}").update().await?;
    event.map_err(|e| laravel::abort_with(400, e.to_string()))
}

/// Acts on a delivery once (`act`), keyed on `delivery` (empty: no key, so always): a duplicate is answered without
/// acting, one being acted on now gets a 409, and a failure releases the claim for the forge's retry.
///
/// # Errors
/// That 409, `act`'s error, or the database's.
pub(crate) async fn act_once(
    delivery: &str,
    act: impl Future<Output = laravel::Result<Value>>,
) -> laravel::Result<Json<Value>> {
    let owner = match super::webhooks::claim_delivery(delivery).await? {
        super::webhooks::DeliveryClaim::Claimed(owner) => owner,
        super::webhooks::DeliveryClaim::Done => return Ok(Json(json!({ "duplicate": "acted on already" }))),
        super::webhooks::DeliveryClaim::InProgress => {
            return Err(laravel::abort_with(409, "this delivery is being acted on now"));
        }
    };
    match act.await {
        Ok(outcome) => {
            super::webhooks::finish_delivery(delivery, &owner).await?;
            Ok(Json(outcome))
        }
        Err(e) => {
            super::webhooks::release_delivery(delivery, &owner).await?;
            Err(e)
        }
    }
}

fn body_budget() -> &'static tokio::sync::Semaphore {
    static BUDGET: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    BUDGET.get_or_init(|| tokio::sync::Semaphore::new(BODY_BUDGET_MB))
}

/// `POST /webhooks/gitlab/{project}`. The project and its secret are checked from the path and headers before the body
/// is read, then where it comes from (gitlab.com's addresses: [`super::webhook_senders`]); then the body
/// ([`read_delivery`]): at most [`MAX_BODY`], within GitLab's own budget, the project's share of it, and a deadline. A
/// delivery is acted on once per project: keyed on GitLab's `Idempotency-Key` (the same on a retry and a "Resend
/// request"), else its `X-Gitlab-Event-UUID`. One about another repository than the link is ignored.
pub async fn receive(Params(pid): Params<String>, request: axum::extract::Request) -> laravel::Result<Json<Value>> {
    let headers = request.headers().clone();
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let (project, expected) = hooked_project(&pid, "gitlab", refused).await?;
    let id = project.id;
    if !same_secret(&expected, &header("x-gitlab-token")) {
        return Err(refused());
    }
    // Only after the secret, so every refusal is a real delivery: from GitLab's new addresses, or a project's own
    // secret sent from elsewhere (super::webhook_senders)
    let forwarded_twice = super::webhook_senders::forwarded_twice(request.headers());
    let request = laravel::http::Request::from_http(request);
    let ip = request.ip();
    let request = request.into_http();
    match super::webhook_senders::gitlab(ip, forwarded_twice, project.repository_url.as_deref()) {
        Sender::Refused => {
            super::webhook_senders::refused(Forge::Gitlab, ip, true).await;
            return Err(laravel::abort_with(403, "not from GitLab's webhook addresses"));
        }
        Sender::Forge => super::webhook_senders::accepted(Forge::Gitlab).await,
        Sender::Outside => {}
    }
    let declared = header("content-length").parse::<usize>().ok();
    let event = read_payload(id, request.into_body(), declared, "GitLab", (|_: &[u8]| true, refused)).await?;
    if !about_linked_repository(&project, &event) {
        return Ok(Json(json!({ "ignored": "not the linked repository's" })));
    }
    let key =
        Some(header("idempotency-key")).filter(|k| !k.is_empty()).unwrap_or_else(|| header("x-gitlab-event-uuid"));
    // Hashed: a key of any length fits the claims table's index
    let delivery =
        if key.is_empty() { String::new() } else { format!("gitlab:{id}:{:x}", Sha256::digest(key.as_bytes())) };
    act_once(&delivery, act(&project, &header("x-gitlab-event"), &event)).await
}

async fn act(project: &Project, kind: &str, event: &Value) -> laravel::Result<Value> {
    let id = project.id;
    Ok(match read_event(kind, event) {
        GitlabEvent::FastForwarded { head, base, head_sha, iid } => {
            let merge_commit = merged_as(project, iid).await.unwrap_or_else(|| head_sha.clone());
            PullRequestMerged { project_id: id, head, base, merge_commit, head_sha: Some(head_sha) }.dispatch().await?;
            json!({ "dispatched": "merged" })
        }
        GitlabEvent::Merged { head, base, merge_commit, head_sha } => {
            PullRequestMerged { project_id: id, head, base, merge_commit, head_sha }.dispatch().await?;
            json!({ "dispatched": "merged" })
        }
        GitlabEvent::Closed { branch, why } => {
            BranchClosed { project_id: id, branch, why: why.to_string() }.dispatch().await?;
            json!({ "dispatched": "closed" })
        }
        GitlabEvent::Reopened { branch } => {
            BranchReopened { project_id: id, branch }.dispatch().await?;
            json!({ "dispatched": "reopened" })
        }
        GitlabEvent::Ignored(why) => json!({ "ignored": why }),
    })
}

/// The commit a fast-forwarded merge request merged as, from GitLab's API, as VisualCI reaches the project
/// (`gitlab_access`, as `report` posts statuses). Asked for at most [`MERGED_COMMIT_SECONDS`]. `None`, logged, when it
/// can't say.
async fn merged_as(project: &Project, iid: i64) -> Option<String> {
    let asked = async {
        let access = super::gitlab_access::access(project).ok_or("VisualCI doesn't reach the project")?;
        let reference = access.repository.id.clone().unwrap_or(access.repository.path);
        let asked = super::gitlab::merged_commit(&access.base, &access.token, &reference, iid).await;
        asked.map_err(|_| "GitLab's API failed")?.ok_or("GitLab named no merged commit, or has no such merge request")
    };
    let wait = std::time::Duration::from_secs(MERGED_COMMIT_SECONDS);
    match tokio::time::timeout(wait, asked).await.unwrap_or(Err("GitLab's API didn't answer in time")) {
        Ok(commit) => Some(commit),
        Err(why) => {
            tracing::warn!(project_id = project.id, iid, why, "a fast-forward merge goes on with its last commit");
            None
        }
    }
}

/// Have VisualCI add the project's webhook, as it reaches the project (its bot, or the project's own token), or set
/// its secret on the hook it already has, and record it as working. `Ok(Err(why))` when it can't: it isn't a
/// Maintainer, or VisualCI doesn't reach the project.
///
/// # Errors
/// When GitLab can't be reached or refuses, or on a database error.
pub async fn add_hook(project: &Project) -> laravel::Result<Result<(), String>> {
    let Some(access) = super::gitlab_access::access(project) else {
        return Ok(Err("this project isn't linked to a GitLab project VisualCI reaches".into()));
    };
    let (base, token, repository) = (access.base.as_str(), access.token.as_str(), &access.repository);
    if super::gitlab::bot_level(base, token, &repository.path).await?.unwrap_or(0) < 40 {
        return Ok(Err(format!(
            "{} to let VisualCI add the webhook, or add it in GitLab yourself",
            access.maintainer_hint()
        )));
    }
    let secret = secret(project).await?;
    match super::gitlab::ensure_hook(base, token, &repository.path, &self::url(project), &secret).await? {
        // GitLab's test delivery reaches `receive`, which records that the hook works: adding it doesn't
        Ok(Some(hook)) => super::gitlab::test_hook(base, token, &repository.path, hook).await,
        Ok(None) => tracing::info!(project_id = project.id, "GitLab didn't name the hook it added: no test delivery"),
        Err(status) => {
            return Ok(Err(format!("GitLab refused to add the webhook (HTTP {status}): add it in GitLab yourself")));
        }
    }
    Ok(Ok(()))
}
