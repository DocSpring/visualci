//! The GitHub App's webhook, `POST /webhooks/github` on the API host (sc-8900, the forge side), ported from today's
//! server. A delivery is checked against `X-Hub-Signature-256` and read into a [`ForgeEvent`]:
//!
//! - merges, closed or reopened pull requests, deleted branches and repository visibility changes are dispatched to
//!   the domain as `forge::events`, once per linked project;
//! - installation changes attach or detach the App's installation on linked projects, so checks stop without errors,
//!   and recheck the access of the people whose memberships those organizations' repositories decide;
//! - membership changes (collaborators, teams, organization members) recheck the people they name ([`RecheckAccess`]);
//! - a GitHub Actions run that was cancelled, failed or timed out closes the builds it was still sending.
//!
//! Every event is safe to receive twice. GitLab's project hooks come with the self-managed instances' port.

use std::collections::{HashMap, HashSet};

use hmac::{Hmac, Mac};
use laravel::db;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use serde_json::{Value, json};
use sha2::Sha256;

use super::events::{BranchClosed, BranchReopened, PullRequestMerged, RepositoryVisibilityChanged};
use super::github_app;
use super::{ForgeKind, Permission, Repository};
use crate::config::{GithubApp, Limits};

/// One delivery, as VisualCI acts on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgeEvent {
    Merged {
        repository: Repository,
        head: String,
        base: String,
        merge_commit: String,
    },
    Closed {
        repository: Repository,
        branch: String,
        why: &'static str,
    },
    Reopened {
        repository: Repository,
        branch: String,
    },
    /// The App was installed on these repositories (`installation` set) or removed from them (`None`).
    Installation {
        installation: Option<String>,
        previous: Option<String>,
        repositories: Vec<Repository>,
    },
    /// These people's access may have changed (GitHub user IDs).
    Access {
        people: Vec<String>,
    },
    /// Anyone's access through this installation may have changed (a team's repositories changed).
    AccessAll {
        installation: String,
    },
    RepositoryChanged {
        repository: Repository,
        private: bool,
    },
    /// Renamed or transferred: the same repository (by ID) at a new URL.
    Moved {
        repository: Repository,
    },
    /// A GitHub Actions run ended without succeeding (`cancelled`, `failure` or `timed_out`): builds it was still
    /// sending are closed at once instead of after the hour the sweep waits.
    RunEnded {
        repository: Repository,
        head_sha: String,
        run_url: String,
        conclusion: String,
    },
    Ignored,
}

/// `X-Hub-Signature-256`: `sha256=` and the body's HMAC-SHA256 under the webhook's secret, compared in constant time.
#[must_use]
pub fn signed(secret: &str, header: &str, body: &[u8]) -> bool {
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

/// The repository an event names, with GitHub's ID for it (which survives a rename).
fn repository(event: &Value) -> Option<Repository> {
    event["repository"]["full_name"]
        .as_str()
        .and_then(Repository::parse)
        .map(|r| r.with_id(event["repository"]["id"].as_i64().map(|i| i.to_string())))
}

/// A pull request's branch: a fork's goes by its head label (`octocat:main`), as the CLI names it, so a fork's `main`
/// isn't taken for the base repository's.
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

/// One delivery (`X-GitHub-Event` and its body) as a [`ForgeEvent`].
///
/// # Errors
/// A message for a merged pull request without its branches or merge commit.
pub fn read_event(kind: &str, event: &Value) -> Result<ForgeEvent, String> {
    let action = event["action"].as_str().unwrap_or_default();
    let installation = event["installation"]["id"].as_i64().map(|i| i.to_string());
    let person = |v: &Value| v["id"].as_i64().map(|i| vec![i.to_string()]).unwrap_or_default();
    Ok(match (kind, action) {
        ("pull_request", "closed") if event["pull_request"]["merged"] == true => {
            let pr = &event["pull_request"];
            let (Some(repository), Some(head), Some(base), Some(merge)) =
                (repository(event), pr_branch(event), pr["base"]["ref"].as_str(), pr["merge_commit_sha"].as_str())
            else {
                return Err("a merged pull request without its branches or merge commit".into());
            };
            ForgeEvent::Merged {
                repository,
                head: head.to_string(),
                base: base.to_string(),
                merge_commit: merge.to_string(),
            }
        }
        ("pull_request", "closed" | "reopened") => match (repository(event), pr_branch(event)) {
            (Some(repository), Some(branch)) if action == "closed" => {
                ForgeEvent::Closed { repository, branch: branch.to_string(), why: "pull_request" }
            }
            (Some(repository), Some(branch)) => ForgeEvent::Reopened { repository, branch: branch.to_string() },
            _ => ForgeEvent::Ignored,
        },
        // A branch deleted: GitHub sends `delete` (ref_type branch) and a `push` with `deleted: true`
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
        // Made public or private, or edited: projects linked to it follow at once
        ("repository", "publicized" | "privatized" | "edited") => match repository(event) {
            Some(repository) => {
                let private = event["repository"]["private"].as_bool().unwrap_or(action == "privatized");
                ForgeEvent::RepositoryChanged { repository, private }
            }
            None => ForgeEvent::Ignored,
        },
        // The same repository at a new URL; links follow by its ID
        ("repository", "renamed" | "transferred") => match repository(event) {
            Some(repository) if repository.id.is_some() => ForgeEvent::Moved { repository },
            _ => ForgeEvent::Ignored,
        },
        // A collaborator added, removed or changed; someone joined or left a team
        ("member" | "membership", _) => ForgeEvent::Access { people: person(&event["member"]) },
        // Someone joined or left the organization
        ("organization", "member_added" | "member_removed") => {
            ForgeEvent::Access { people: person(&event["membership"]["user"]) }
        }
        // A team's repositories or permission changed, or it was deleted
        ("team", "added_to_repository" | "removed_from_repository" | "edited" | "deleted") => match installation {
            Some(installation) => ForgeEvent::AccessAll { installation },
            None => ForgeEvent::Ignored,
        },
        // A workflow run that ended without succeeding: the builds it was still sending won't be finalized
        ("workflow_run", "completed") => {
            let run = &event["workflow_run"];
            match (repository(event), run["head_sha"].as_str(), run["html_url"].as_str(), run["conclusion"].as_str()) {
                (Some(repository), Some(sha), Some(url), Some(c @ ("cancelled" | "failure" | "timed_out"))) => {
                    ForgeEvent::RunEnded {
                        repository,
                        head_sha: sha.to_string(),
                        run_url: url.to_string(),
                        conclusion: c.to_string(),
                    }
                }
                _ => ForgeEvent::Ignored,
            }
        }
        _ => ForgeEvent::Ignored,
    })
}

/// A project linked to a repository.
struct Linked {
    id: i64,
    organization_id: i64,
    installation: Option<String>,
}

/// The GitHub projects linked to a repository: by GitHub's permanent ID when the delivery has it (a renamed repository
/// is still the same one, and a new repository that took the old name isn't), and links whose ID isn't known yet by
/// URL, which get the ID now.
async fn linked(repository: &Repository) -> laravel::Result<Vec<Linked>> {
    let (id, url) = (repository.id.clone(), repository.url.to_lowercase());
    if id.is_some() {
        db::query!(
            "UPDATE projects SET repository_id = {id}, updated_at = now() \
             WHERE forge = 'github' AND repository_id IS NULL AND lower(repository_url) = {url}"
        )
        .update()
        .await?;
    }
    let rows = db::query!(
        "SELECT id, organization_id, forge_installation FROM projects WHERE forge = 'github' AND ( \
           ({id}::text IS NOT NULL AND repository_id = {id}) \
           OR (({id}::text IS NULL OR repository_id IS NULL) AND lower(repository_url) = {url}))"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| {
            Ok(Linked {
                id: r.try_get("id")?,
                organization_id: r.try_get("organization_id")?,
                installation: r.try_get("forge_installation")?,
            })
        })
        .collect()
}

/// The GitHub projects linked to any of these repositories, as [`linked`] finds them, in two queries however many
/// there are (an installation's delivery lists every repository it was granted).
async fn linked_any(repositories: &[Repository]) -> laravel::Result<Vec<Linked>> {
    if repositories.is_empty() {
        return Ok(Vec::new());
    }
    let list = Value::Array(repositories.iter().map(|r| json!({ "id": r.id, "url": r.url.to_lowercase() })).collect())
        .to_string();
    db::query!(
        "WITH r AS (SELECT * FROM jsonb_to_recordset({list}::jsonb) AS x(id text, url text) WHERE id IS NOT NULL) \
         UPDATE projects p SET repository_id = r.id, updated_at = now() FROM r \
         WHERE p.forge = 'github' AND p.repository_id IS NULL AND lower(p.repository_url) = r.url"
    )
    .update()
    .await?;
    let rows = db::query!(
        "WITH r AS (SELECT * FROM jsonb_to_recordset({list}::jsonb) AS x(id text, url text)) \
         SELECT DISTINCT p.id, p.organization_id, p.forge_installation FROM projects p JOIN r ON p.forge = 'github' \
           AND ((r.id IS NOT NULL AND p.repository_id = r.id) \
             OR ((r.id IS NULL OR p.repository_id IS NULL) AND lower(p.repository_url) = r.url)) \
         ORDER BY p.id"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| {
            Ok(Linked {
                id: r.try_get("id")?,
                organization_id: r.try_get("organization_id")?,
                installation: r.try_get("forge_installation")?,
            })
        })
        .collect()
}

/// GitHub sends deliveries of up to 25 MB.
pub const MAX_BODY: usize = 25 * 1024 * 1024;

/// The most delivery bodies one process reads at once before checking their signatures, in megabytes: each request
/// holds a share of it (its `Content-Length`, rounded up, or 25 MB without one) while its body is read and checked, so
/// many large requests at once can't use up memory. A request that waits more than [`BODY_WAIT_SECONDS`] for a share
/// gets a 503, which GitHub's delivery log shows as failed.
pub const IN_FLIGHT_BODY_MB: u32 = 100;
const BODY_WAIT_SECONDS: u64 = 5;

fn body_budget() -> &'static tokio::sync::Semaphore {
    static BUDGET: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    BUDGET.get_or_init(|| tokio::sync::Semaphore::new(IN_FLIGHT_BODY_MB as usize))
}

/// Whether a signature header has the shape GitHub sends (`sha256=` and 64 hex digits): anything else is refused
/// before the body is read.
fn well_formed(header: &str) -> bool {
    header.strip_prefix("sha256=").is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Who has claimed an installation, which decides its limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Claim {
    /// Nobody: no organization set up for it and no project linked through it. Nothing of a customer's depends on its
    /// deliveries.
    Unclaimed,
    /// An organization on the free plan (anyone with a GitHub account can make one by installing the App on their own
    /// account and setting it up).
    Free,
    /// An organization on a paid plan (team, or staff).
    Paid,
}

impl Claim {
    #[must_use]
    pub fn claimed(self) -> bool {
        self != Self::Unclaimed
    }
}

/// Who has claimed an installation: the best plan among the organization it's set up for and those whose projects
/// link through it.
///
/// # Errors
/// On a database error.
pub async fn claim(installation: &str) -> laravel::Result<Claim> {
    let id = installation.to_string();
    let best: Option<i32> = db::query!(
        "SELECT COALESCE(MAX(CASE WHEN o.plan IN ('team', 'staff') THEN 2 ELSE 1 END), 0)::INT FROM ( \
           SELECT organization_id FROM github_installations \
             WHERE installation_id = {id} AND organization_id IS NOT NULL \
           UNION SELECT organization_id FROM projects WHERE forge = 'github' AND forge_installation = {id}) x \
         JOIN organizations o ON o.id = x.organization_id"
    )
    .scalar()
    .await?;
    Ok(match best.unwrap_or(0) {
        0 => Claim::Unclaimed,
        1 => Claim::Free,
        _ => Claim::Paid,
    })
}

/// Whether anyone has claimed an installation ([`claim`]).
///
/// # Errors
/// On a database error.
pub async fn claimed(installation: &str) -> laravel::Result<bool> {
    Ok(claim(installation).await?.claimed())
}

/// What the limits said about a delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Accepted,
    /// Over a limit: a claimed installation's delivery is kept for later ([`super::deliveries::defer`]), an unclaimed
    /// one's dropped with a 202.
    Over,
}

/// The counts a delivery is checked against (`config::Limits`), its installation's first:
///
/// - a paid installation: `webhooks_per_installation` a minute, and nothing shared, so no amount of others' traffic
///   holds up a paying customer's;
/// - a free one: `webhooks_per_free_installation`, and the shared `webhooks_total`;
/// - an unclaimed one: `webhooks_per_unclaimed_installation`, every unclaimed installation together
///   `webhooks_unclaimed_total`, and `webhooks_total`. Its `installation` deliveries (installed, suspended, removed:
///   only a person in GitHub's pages makes them) count only in `webhooks_total`, so a flood can't drop the one that
///   lets someone set it up;
/// - a delivery naming no installation: `webhooks_total`.
#[must_use]
pub fn counts(
    limits: &Limits,
    kind: &str,
    installation: Option<&str>,
    claim: Claim,
) -> Vec<(String, laravel::rate_limit::Limit)> {
    use laravel::rate_limit::Limit;
    let total = ("webhooks:github".to_string(), Limit::per_minute(limits.webhooks_total.max(1)));
    let Some(id) = installation else { return vec![total] };
    let own = |n: u32| (format!("webhooks:github:{id}"), Limit::per_minute(n.max(1)));
    match claim {
        Claim::Paid => vec![own(limits.webhooks_per_installation)],
        Claim::Free => vec![own(limits.webhooks_per_free_installation), total],
        Claim::Unclaimed if kind == "installation" => vec![total],
        Claim::Unclaimed => vec![
            own(limits.webhooks_per_unclaimed_installation),
            ("webhooks:github:unclaimed".into(), Limit::per_minute(limits.webhooks_unclaimed_total.max(1))),
            total,
        ],
    }
}

/// What a delivery whose counts couldn't be read (the cache store failing, or its buckets contended past the
/// framework's retries, as in a flood) gets: never accepted outright, since that's when the limits matter most. A
/// claimed installation's is kept for later (whose own write fails, with a 5xx GitHub logs as failed, if the database
/// is down); an unclaimed one's is dropped.
#[must_use]
pub const fn when_uncounted(_claim: Claim) -> Admission {
    Admission::Over
}

/// Count a delivery against its limits ([`counts`]), taking one from each in turn; when a later count refuses, the
/// earlier ones get theirs back, so a refused delivery costs its installation nothing (and the drain doesn't pay
/// twice).
///
/// GitHub never redelivers on its own, so over a limit a claimed installation's delivery is kept and acted on later at
/// the allowed rate; an unclaimed one's is dropped with a 202.
pub async fn admit(limits: &Limits, kind: &str, installation: Option<&str>, claim: Claim) -> Admission {
    use laravel_cache::rate_limit::Bucket;
    let mut taken: Vec<Bucket> = Vec::new();
    let mut outcome = Admission::Accepted;
    for (key, limit) in counts(limits, kind, installation, claim) {
        match Bucket::new(&key, limit).attempt().await {
            Ok(Ok((_, bucket))) => taken.push(bucket),
            Ok(Err(_)) => {
                outcome = Admission::Over;
                break;
            }
            Err(e) => {
                tracing::error!(error = %e, key, ?claim, "webhook limits: the count couldn't be read; not accepting it now");
                outcome = when_uncounted(claim);
                break;
            }
        }
    }
    if outcome != Admission::Accepted {
        for bucket in &taken {
            if let Err(e) = bucket.give_back().await {
                tracing::warn!(error = %e, "webhook limits: couldn't give a count back");
            }
        }
    }
    outcome
}

/// Log a dropped delivery at most once a minute per installation in each process, so a flood doesn't flood the log.
fn log_dropped(installation: Option<&str>, kind: &str, delivery: &str) {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    type Dropped = HashMap<String, (Option<Instant>, u64)>;
    static LAST: OnceLock<Mutex<Dropped>> = OnceLock::new();
    let key = installation.unwrap_or("-").to_string();
    let mut last = LAST.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap_or_else(|e| e.into_inner());
    if last.len() > 10_000 {
        last.clear();
    }
    let now = Instant::now();
    let entry = last.entry(key).or_insert((None, 0));
    entry.1 += 1;
    if entry.0.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(60)) {
        let dropped = std::mem::take(&mut entry.1);
        entry.0 = Some(now);
        tracing::warn!(
            forge = "github",
            installation,
            kind,
            delivery,
            dropped,
            "webhook deliveries dropped: over the limit"
        );
    }
}

/// Whether a claimed installation's delivery (by `X-GitHub-Delivery`) was acted on already: GitHub may send one twice
/// (a redelivery of one that ran past its 10-second wait).
///
/// # Errors
/// On a database error.
pub async fn seen(delivery: &str) -> laravel::Result<bool> {
    if delivery.is_empty() {
        return Ok(false);
    }
    let guid = delivery.to_string();
    let found: Option<bool> =
        db::query!("SELECT EXISTS (SELECT 1 FROM webhook_deliveries_seen WHERE delivery = {guid})").scalar().await?;
    Ok(found.unwrap_or(false))
}

/// Remember that a claimed installation's delivery was acted on ([`seen`]). Kept three days (the redelivery check).
///
/// # Errors
/// On a database error.
pub async fn mark_seen(delivery: &str) -> laravel::Result<()> {
    if delivery.is_empty() {
        return Ok(());
    }
    let guid = delivery.to_string();
    db::query!("INSERT INTO webhook_deliveries_seen (delivery) VALUES ({guid}) ON CONFLICT (delivery) DO NOTHING")
        .insert()
        .await?;
    Ok(())
}

/// `POST /webhooks/github`. The signature is checked before anything else: a missing or malformed one before the body
/// is read (each body read holds a share of [`IN_FLIGHT_BODY_MB`]), a wrong one before the body is parsed, and neither
/// touches the database. Then:
///
/// - a claimed installation's delivery already acted on is answered as a duplicate;
/// - one for a claimed installation with deliveries kept for later is kept too, behind them, so they're acted on in
///   order;
/// - the rest are counted against their limits ([`admit`]) and acted on ([`process`]), or over them kept for later (a
///   claimed installation's: a 202, or a 503 when what's kept is at its cap, so GitHub logs it as failed and the
///   redelivery check sends it again) or dropped (an unclaimed one's, with a 202).
pub async fn github(
    app: laravel::config::Section<GithubApp>,
    limits: laravel::config::Section<Limits>,
    request: laravel::http::Request,
) -> laravel::Result<laravel::http::Response> {
    let Some(secret) = app.webhook_secret.clone().filter(|s| !s.is_empty()) else {
        return Err(laravel::abort(404));
    };
    let header = |name: &str| request.header(name).unwrap_or_default().to_string();
    let signature = header("x-hub-signature-256");
    if !well_formed(&signature) {
        return Err(laravel::abort_with(401, "bad signature"));
    }
    let (kind, delivery) = (header("x-github-event"), header("x-github-delivery"));
    let declared = header("content-length").parse::<usize>().ok().filter(|n| *n <= MAX_BODY);
    let share = u32::try_from(declared.map_or(25, |n| n.div_ceil(1024 * 1024)).clamp(1, 25)).unwrap_or(25);
    let Ok(Ok(permit)) =
        tokio::time::timeout(std::time::Duration::from_secs(BODY_WAIT_SECONDS), body_budget().acquire_many(share))
            .await
    else {
        return Ok(laravel::http::Response::new("busy: try again shortly")
            .with_status(503)
            .with_header("retry-after", "5"));
    };
    let body = axum::body::to_bytes(request.into_http().into_body(), MAX_BODY)
        .await
        .map_err(|_| laravel::abort_with(413, "a delivery is at most 25 MB"))?;
    if !signed(&secret, &signature, &body) {
        return Err(laravel::abort_with(401, "bad signature"));
    }
    let event: Value = serde_json::from_slice(&body).map_err(|e| laravel::abort_with(400, e.to_string()))?;
    drop(permit);
    let installation = event["installation"]["id"].as_i64().map(|i| i.to_string());
    let claim = match &installation {
        Some(id) => claim(id).await?,
        // GitHub App deliveries name their installation; the few that don't (a ping) count against the total
        None => Claim::Free,
    };
    let keep = |status: u16, outcome: Value| Ok(laravel::http::Response::new(Json(outcome)).with_status(status));
    if let Some(id) = installation.as_deref().filter(|_| claim.claimed()) {
        if seen(&delivery).await? {
            return keep(200, json!({ "duplicate": "acted on already" }));
        }
        if super::deliveries::has_deferred(id).await? {
            let (status, outcome) = super::deliveries::defer(&limits, claim, id, &delivery, &kind, &body).await?;
            return keep(status, outcome);
        }
    }
    if admit(&limits, &kind, installation.as_deref(), claim).await == Admission::Over {
        if let Some(id) = installation.as_deref().filter(|_| claim.claimed()) {
            let (status, outcome) = super::deliveries::defer(&limits, claim, id, &delivery, &kind, &body).await?;
            return keep(status, outcome);
        }
        log_dropped(installation.as_deref(), &kind, &delivery);
        return keep(202, json!({ "dropped": "over the limit" }));
    }
    let outcome = process(&app, &kind, &event, claim.claimed()).await?;
    if installation.is_some() && claim.claimed() {
        mark_seen(&delivery).await?;
    }
    tracing::info!(forge = "github", kind, delivery, ?claim, outcome = %outcome, "webhook");
    Ok(laravel::http::Response::new(Json(outcome)))
}

/// Act on one verified delivery (its `X-GitHub-Event` and parsed body): now, or later when it was kept over the limit.
///
/// # Errors
/// 400 for a delivery VisualCI can't read; database and GitHub errors.
pub async fn process(app: &GithubApp, kind: &str, event: &Value, claimed: bool) -> laravel::Result<Value> {
    let read = read_event(kind, event).map_err(|e| laravel::abort_with(400, e))?;
    let mut outcome = handle(app, read, claimed).await?;
    // Installations recorded (after `handle` has attached the projects already linked)
    let installations = super::installations::from_webhook(kind, event).await?;
    if !installations.is_null()
        && let Some(map) = outcome.as_object_mut()
    {
        map.insert("installations".into(), installations);
    }
    Ok(outcome)
}

/// Act on one event; returns what happened, for the delivery's log on GitHub. `claimed` is whether anyone has claimed
/// the delivery's installation ([`claimed`]): an unclaimed one's membership changes recheck nobody, since no
/// organization's access comes through it.
///
/// Each event costs a fixed number of queries and GitHub calls, whatever its size: an installation's repositories are
/// looked up in one query, and GitHub is asked whether the installation exists only when a project would change.
///
/// # Errors
/// On a database error.
pub async fn handle(app: &GithubApp, event: ForgeEvent, claimed: bool) -> laravel::Result<Value> {
    Ok(match event {
        ForgeEvent::Merged { repository, head, base, merge_commit } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                PullRequestMerged {
                    project_id: p.id,
                    head: head.clone(),
                    base: base.clone(),
                    merge_commit: merge_commit.clone(),
                }
                .dispatch()
                .await?;
            }
            json!({ "dispatched": projects.len() })
        }
        ForgeEvent::Closed { repository, branch, why } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                BranchClosed { project_id: p.id, branch: branch.clone(), why: why.to_string() }.dispatch().await?;
            }
            json!({ "dispatched": projects.len() })
        }
        ForgeEvent::Reopened { repository, branch } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                BranchReopened { project_id: p.id, branch: branch.clone() }.dispatch().await?;
            }
            json!({ "dispatched": projects.len() })
        }
        ForgeEvent::RepositoryChanged { repository, private } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                RepositoryVisibilityChanged { project_id: p.id, private }.dispatch().await?;
            }
            json!({ "dispatched": projects.len() })
        }
        ForgeEvent::Moved { repository } => {
            let (id, url) = (repository.id.clone(), repository.url.clone());
            let moved = db::query!(
                "UPDATE projects SET repository_url = {url}, updated_at = now() \
                 WHERE forge = 'github' AND repository_id = {id} AND repository_url IS DISTINCT FROM {url}"
            )
            .update()
            .await?;
            json!({ "moved": moved })
        }
        ForgeEvent::Installation { installation, previous, repositories } => {
            let mut changes = Vec::new();
            for p in linked_any(&repositories).await? {
                // Removal only from the installation being removed; a project already on another keeps it
                if previous.is_some() && p.installation != previous {
                    continue;
                }
                if p.installation == installation {
                    continue;
                }
                changes.push(p);
            }
            // A stale or redelivered "created" mustn't attach an installation that's gone
            if !changes.is_empty()
                && let Some(id) = &installation
                && !github_app::installation_exists(app, id).await?
            {
                return Ok(json!({ "ignored": "no such installation" }));
            }
            let mut affected = HashSet::new();
            for p in &changes {
                let (id, to) = (p.id, installation.clone());
                db::query!("UPDATE projects SET forge_installation = {to}, updated_at = now() WHERE id = {id}")
                    .update()
                    .await?;
                affected.insert(p.organization_id);
            }
            recheck_organizations(affected.into_iter().collect()).await?;
            let changed = changes.len();
            if installation.is_some() { json!({ "linked": changed }) } else { json!({ "unlinked": changed }) }
        }
        ForgeEvent::Access { .. } if !claimed => json!({ "ignored": "unclaimed installation" }),
        ForgeEvent::Access { people } => {
            let mut users = Vec::new();
            for person in people {
                let found: Option<i64> = db::query!(
                    "SELECT user_id FROM identities WHERE forge = 'github' AND site = '' AND forge_user_id = {person}"
                )
                .scalar()
                .await?;
                users.extend(found);
            }
            let n = users.len();
            queue_recheck(users).await?;
            json!({ "rechecking": n })
        }
        ForgeEvent::AccessAll { installation } => {
            let orgs: Vec<i64> = db::query!(
                "SELECT DISTINCT organization_id FROM projects WHERE forge = 'github' AND forge_installation = {installation}"
            )
            .select()
            .await?
            .iter()
            .map(|r| r.try_get("organization_id"))
            .collect::<Result<_, _>>()?;
            recheck_organizations(orgs).await?;
            json!({ "rechecking": "installation" })
        }
        ForgeEvent::RunEnded { repository, head_sha, run_url, conclusion } => {
            let projects: Vec<i64> = linked(&repository).await?.iter().map(|p| p.id).collect();
            let closed =
                crate::domain::processing::close_for_ended_run(&projects, &head_sha, &run_url, &conclusion).await?;
            json!({ "closed": closed })
        }
        ForgeEvent::Ignored => json!({ "ignored": true }),
    })
}

/// Recheck everyone whose membership in these organizations GitHub decides.
async fn recheck_organizations(orgs: Vec<i64>) -> laravel::Result<()> {
    let mut users = HashSet::new();
    for org in orgs {
        let rows = db::query!("SELECT user_id FROM memberships WHERE organization_id = {org} AND source = 'github'")
            .select()
            .await?;
        for r in rows {
            users.insert(r.try_get::<i64>("user_id")?);
        }
    }
    queue_recheck(users.into_iter().collect()).await
}

/// Queue these people for the next [`RecheckAccess`] run: they wait in `access_rechecks`, and the debounced run
/// rechecks everyone waiting at once.
///
/// # Errors
/// On a database or queue error.
pub async fn queue_recheck(user_ids: Vec<i64>) -> laravel::Result<()> {
    if user_ids.is_empty() {
        return Ok(());
    }
    wait_for_recheck(&user_ids).await?;
    RecheckAccess { user_ids }.dispatch().await?;
    Ok(())
}

/// Add people to `access_rechecks` (those whose accounts still exist).
async fn wait_for_recheck(user_ids: &[i64]) -> laravel::Result<()> {
    for &user_id in user_ids {
        db::query!(
            "INSERT INTO access_rechecks (user_id) SELECT id FROM users WHERE id = {user_id} \
             ON CONFLICT (user_id) DO NOTHING"
        )
        .insert()
        .await?;
    }
    Ok(())
}

/// Recheck people's memberships from GitHub through the App ([`recheck`]): everyone waiting in `access_rechecks`, and
/// `user_ids`. Debounced: deliveries in a burst (a team's repositories changed, members added one by one) make one run
/// that lists every linked repository's collaborators once, 30 seconds after the last of them and at most 2 minutes
/// after the first. When GitHub can't answer, the people go back to wait for the retry or the hourly sync, which
/// rechecks everyone.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RecheckAccess {
    pub user_ids: Vec<i64>,
}

#[job(debounce_for = 30.seconds(), max_wait = 2.minutes())]
impl RecheckAccess {
    async fn handle(self, app: laravel::config::Section<GithubApp>) -> laravel::Result<()> {
        super::calls::in_job("RecheckAccess", async move {
            let mut users: HashSet<i64> = self.user_ids.iter().copied().collect();
            let waiting = db::query!("DELETE FROM access_rechecks RETURNING user_id").select().await?;
            for r in waiting {
                users.insert(r.try_get::<i64>("user_id")?);
            }
            let users: Vec<i64> = users.into_iter().collect();
            if let Err(e) = recheck(&app, &users).await {
                wait_for_recheck(&users).await?;
                return Err(e);
            }
            Ok(())
        })
        .await
    }
}

/// Who can reach each linked GitHub repository, from one listing of its collaborators.
#[derive(Debug, Default)]
pub struct Reach {
    /// GitHub user ID -> the repositories they're a collaborator on, with their permission.
    pub people: HashMap<String, Vec<(Repository, Permission)>>,
    /// GitHub repository ID -> GitHub user ID -> permission. A repository the App can't see any more has no entry.
    pub repositories: HashMap<String, HashMap<String, Permission>>,
}

/// List every linked repository's collaborators once: one installation token per installation, each repository's
/// path looked up by GitHub's ID so a rename can't mislead it. A repository the installation can't see any more
/// gives nobody anything.
///
/// # Errors
/// When GitHub can't answer for some repository (a partial answer would drop people), when its rate limit is low, or
/// on a database error.
pub async fn reach(app: &GithubApp) -> laravel::Result<Reach> {
    let rows = db::query!(
        "SELECT DISTINCT repository_id, forge_installation FROM projects \
         WHERE forge = 'github' AND repository_id IS NOT NULL AND forge_installation IS NOT NULL"
    )
    .select()
    .await?;
    let mut tokens: HashMap<String, String> = HashMap::new();
    let mut reach = Reach::default();
    for r in rows {
        let (repository_id, installation): (String, String) =
            (r.try_get("repository_id")?, r.try_get("forge_installation")?);
        let token = match tokens.get(&installation) {
            Some(t) => t.clone(),
            None => {
                let t = github_app::installation_token(app, &installation).await?;
                tokens.insert(installation.clone(), t.clone());
                t
            }
        };
        let Some(path) = github_app::repository_path(&token, &repository_id).await? else { continue };
        let Some(repository) = Repository::parse(&path) else { continue };
        let repository = repository.with_id(Some(repository_id.clone()));
        let people = reach.repositories.entry(repository_id).or_default();
        for (person, permission) in github_app::collaborators(&token, &path).await? {
            people.insert(person.clone(), permission);
            reach.people.entry(person).or_default().push((repository.clone(), permission));
        }
    }
    Ok(reach)
}

/// GitHub user IDs of these people, where they have one.
async fn github_ids(user_ids: &[i64]) -> laravel::Result<HashMap<i64, String>> {
    let mut ids = HashMap::new();
    for &user_id in user_ids {
        if let Some(id) = db::query!(
            "SELECT forge_user_id FROM identities WHERE user_id = {user_id} AND forge = 'github' AND site = '' \
             ORDER BY id LIMIT 1"
        )
        .scalar::<String>()
        .await?
        {
            ids.insert(user_id, id);
        }
    }
    Ok(ids)
}

/// Apply what `reach` found to these people's memberships, as a sign-in does (`auth::memberships::apply`). Returns
/// how many changed.
///
/// # Errors
/// On a database error.
pub async fn apply_reach(reach: &Reach, user_ids: &[i64]) -> laravel::Result<usize> {
    let mut changed = 0;
    for (user_id, github_id) in github_ids(user_ids).await? {
        let list = reach.people.get(&github_id).cloned().unwrap_or_default();
        changed += crate::auth::memberships::apply(user_id, ForgeKind::Github, "", &list).await?;
    }
    Ok(changed)
}

/// Recheck people's memberships from GitHub through the App: [`reach`], then [`apply_reach`]. Nobody's memberships
/// change unless every repository was read. Returns how many changed.
///
/// # Errors
/// When GitHub can't answer for some repository (or its rate limit is low), or on a database error.
pub async fn recheck(app: &GithubApp, user_ids: &[i64]) -> laravel::Result<usize> {
    if github_ids(user_ids).await?.is_empty() {
        return Ok(0);
    }
    let reach = reach(app).await?;
    apply_reach(&reach, user_ids).await
}
