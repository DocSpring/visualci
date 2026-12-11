//! A Forgejo repository's webhook, `POST /webhooks/forgejo/{project}` on the API host (sc-8518). Like GitLab's
//! (`gitlab_webhook`), each linked project has a hook of its own with a secret of its own; Forgejo signs each delivery
//! with it (`X-Gitea-Signature`, the hex HMAC-SHA256 of the body; Gitea sends the same header). A delivery is read
//! into the domain's forge events, for that one project:
//!
//! - a merged pull request carries its approvals to the target branch (`PullRequestMerged`): its merge commit, which
//!   Forgejo names for every merge style (a fast-forward's is the pull request's own last commit);
//! - a closed or reopened pull request closes or reopens its branch's builds;
//! - a deleted branch closes its builds.
//!
//! Only deliveries about the linked repository count, each once (`X-Gitea-Delivery`). A pull request from a fork is
//! ignored: its branch name could be the repository's own branch of the same name. Forgejo sends no event for a
//! rename or a transfer; the hourly sync follows them. Any verified delivery (Forgejo's "Test delivery" included)
//! records that the hook works.

use hmac::{Hmac, Mac};
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::events::{BranchClosed, BranchReopened, PullRequestMerged};
use super::gitlab_webhook::{MAX_BODY, read_delivery};
use crate::models::Project;

/// What one delivery means for its project.
#[derive(Debug, PartialEq, Eq)]
pub enum ForgejoEvent {
    Merged { head: String, base: String, merge_commit: String, head_sha: Option<String> },
    Closed { branch: String, why: &'static str },
    Reopened { branch: String },
    Ignored(&'static str),
}

/// One delivery (`X-Gitea-Event` and its body) as a [`ForgejoEvent`].
#[must_use]
pub fn read_event(kind: &str, event: &Value) -> ForgejoEvent {
    match kind {
        "pull_request" => pull_request(event),
        "delete" if event["ref_type"] == "branch" => match event["ref"].as_str().filter(|b| !b.is_empty()) {
            Some(branch) => ForgejoEvent::Closed { branch: branch.to_string(), why: "branch_deleted" },
            None => ForgejoEvent::Ignored("a deleted branch without its name"),
        },
        "delete" => ForgejoEvent::Ignored("a deleted tag"),
        _ => ForgejoEvent::Ignored("not an event VisualCI uses"),
    }
}

fn pull_request(event: &Value) -> ForgejoEvent {
    let pr = &event["pull_request"];
    let (head_repo, base_repo) = (pr["head"]["repo"]["id"].as_i64(), pr["base"]["repo"]["id"].as_i64());
    if head_repo.is_none() || head_repo != base_repo {
        return ForgejoEvent::Ignored("a pull request from a fork");
    }
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let Some(branch) = text(&pr["head"]["ref"]) else {
        return ForgejoEvent::Ignored("a pull request without its branch");
    };
    match event["action"].as_str().unwrap_or_default() {
        "closed" if pr["merged"] == true => {
            let head_sha = text(&pr["head"]["sha"]);
            let Some(base) = text(&pr["base"]["ref"]) else {
                return ForgejoEvent::Ignored("a merged pull request without its target branch");
            };
            match text(&pr["merge_commit_sha"]).or_else(|| head_sha.clone()) {
                Some(merge_commit) => ForgejoEvent::Merged { head: branch, base, merge_commit, head_sha },
                None => ForgejoEvent::Ignored("a merged pull request without its commits"),
            }
        }
        "closed" => ForgejoEvent::Closed { branch, why: "pull_request" },
        "reopened" => ForgejoEvent::Reopened { branch },
        _ => ForgejoEvent::Ignored("a pull request opened or updated"),
    }
}

/// Whether `signature` (hex) is the body's HMAC-SHA256 with `secret`, compared in constant time.
#[must_use]
pub fn signed(secret: &str, body: &[u8], signature: &str) -> bool {
    let Ok(given) = hex::decode(signature.trim()) else { return false };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else { return false };
    mac.update(body);
    mac.verify_slice(&given).is_ok()
}

/// The project's webhook URL, on the API host.
#[must_use]
pub fn url(project: &Project) -> String {
    format!("{}/webhooks/forgejo/{}", crate::http::ui::projects::api_url(), project.pid)
}

/// Whether a delivery is about the project's linked repository: Forgejo's repository ID when the link has one, else
/// its `owner/name`. A hook set up on another repository, even with this project's secret, acts on nothing here.
#[must_use]
pub fn about_linked_repository(project: &Project, event: &Value) -> bool {
    let sent = &event["repository"];
    if let Some(linked) = project.repository_id.as_deref() {
        return sent["id"].as_i64().is_some_and(|id| id.to_string() == linked);
    }
    let path = project.repository_url.as_deref().and_then(super::Repository::parse_forgejo).map(|r| r.path);
    path.is_some_and(|p| sent["full_name"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(&p)))
}

/// The answer to any delivery that isn't verified: the same 401 whether the project exists, is linked to Forgejo or
/// has a secret yet.
fn refused() -> laravel::Error {
    laravel::abort_with(401, "unknown project or wrong X-Gitea-Signature")
}

/// `POST /webhooks/forgejo/{project}`. The project and its secret are found from the path before the body is read;
/// the body is read within the per-project budget GitLab's hooks share (`gitlab_webhook::read_delivery`), then its
/// signature checked. A delivery is acted on once per project, keyed on `X-Gitea-Delivery`.
pub async fn receive(Params(pid): Params<String>, request: axum::extract::Request) -> laravel::Result<Json<Value>> {
    let headers = request.headers().clone();
    let header = |names: &[&str]| {
        names
            .iter()
            .find_map(|n| headers.get(*n).and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty()))
            .unwrap_or_default()
            .to_string()
    };
    let Ok(pid) = pid.parse::<laravel::str::Uuid>() else { return Err(refused()) };
    let project = Project::query().filter(Project::pid.eq(pid)).first().await?;
    let Some(project) = project.filter(|p| p.forge.as_deref() == Some("forgejo") && p.deleted_at.is_none()) else {
        return Err(refused());
    };
    let id = project.id;
    let sealed: Option<String> =
        db::query!("SELECT gitlab_webhook_secret_enc FROM projects WHERE id = {id}").scalar().await?.flatten();
    let Some(expected) = sealed.and_then(|s| laravel::crypt::decrypt_string(&s).ok()) else { return Err(refused()) };
    let signature = header(&["x-gitea-signature", "x-forgejo-signature"]);
    if signature.is_empty() {
        return Err(refused());
    }
    let too_large = || laravel::abort_with(413, "a Forgejo delivery is at most 2 MB");
    let declared = header(&["content-length"]).parse::<usize>().ok();
    if declared.is_some_and(|n| n > MAX_BODY) {
        return Err(too_large());
    }
    let (body, permits) = match read_delivery(id, request.into_body(), declared).await {
        Ok(read) => read,
        Err("too large") => return Err(too_large()),
        Err("too slow") => return Err(laravel::abort_with(408, "the delivery's body arrived too slowly")),
        Err(_) => return Err(laravel::abort_with(503, "busy: try again shortly")),
    };
    if !signed(&expected, &body, &signature) {
        return Err(refused());
    }
    let event = serde_json::from_slice::<Value>(&body);
    drop((body, permits));
    db::query!("UPDATE projects SET forge_webhook_at = now() WHERE id = {id}").update().await?;
    let event = event.map_err(|e| laravel::abort_with(400, e.to_string()))?;
    if !about_linked_repository(&project, &event) {
        return Ok(Json(json!({ "ignored": "not the linked repository's" })));
    }
    let key = header(&["x-gitea-delivery", "x-forgejo-delivery"]);
    let delivery =
        if key.is_empty() { String::new() } else { format!("forgejo:{id}:{:x}", Sha256::digest(key.as_bytes())) };
    let owner = match super::webhooks::claim_delivery(&delivery).await? {
        super::webhooks::DeliveryClaim::Claimed(owner) => owner,
        super::webhooks::DeliveryClaim::Done => return Ok(Json(json!({ "duplicate": "acted on already" }))),
        super::webhooks::DeliveryClaim::InProgress => {
            return Err(laravel::abort_with(409, "this delivery is being acted on now"));
        }
    };
    match act(id, &header(&["x-gitea-event", "x-forgejo-event"]), &event).await {
        Ok(outcome) => {
            super::webhooks::finish_delivery(&delivery, &owner).await?;
            Ok(Json(outcome))
        }
        Err(e) => {
            super::webhooks::release_delivery(&delivery, &owner).await?;
            Err(e)
        }
    }
}

async fn act(project_id: i64, kind: &str, event: &Value) -> laravel::Result<Value> {
    Ok(match read_event(kind, event) {
        ForgejoEvent::Merged { head, base, merge_commit, head_sha } => {
            PullRequestMerged { project_id, head, base, merge_commit, head_sha }.dispatch().await?;
            json!({ "dispatched": "merged" })
        }
        ForgejoEvent::Closed { branch, why } => {
            BranchClosed { project_id, branch, why: why.to_string() }.dispatch().await?;
            json!({ "dispatched": "closed" })
        }
        ForgejoEvent::Reopened { branch } => {
            BranchReopened { project_id, branch }.dispatch().await?;
            json!({ "dispatched": "reopened" })
        }
        ForgejoEvent::Ignored(why) => json!({ "ignored": why }),
    })
}

/// Add the project's webhook with `token` (VisualCI's bot or the organization's token, when it's an admin of the
/// repository, or a person's one-time `write:repository` token from `forgejo_hooks`), or set the secret on the hook
/// it already has. Forgejo's test delivery then records that it works. `Ok(Err(status))` when Forgejo refused it
/// (403: the token's user isn't an admin of the repository).
///
/// # Errors
/// When Forgejo can't be reached or fails, or on a database error.
pub async fn add_hook(project: &Project, base: &str, token: &str) -> laravel::Result<Result<(), u16>> {
    let Some(repository) = project.repository_url.as_deref().and_then(super::Repository::parse_forgejo) else {
        return Ok(Err(404));
    };
    let secret = super::gitlab_webhook::secret(project).await?;
    match super::forgejo::ensure_hook(base, token, &repository.path, &url(project), &secret).await? {
        Ok(hook) => {
            super::forgejo::test_hook(base, token, &repository.path, hook).await;
            Ok(Ok(()))
        }
        Err(status) => Ok(Err(status)),
    }
}
