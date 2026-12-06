//! The GitHub App's webhook, `POST /webhooks/github` on the API host (sc-8900, the forge side), ported from today's
//! server. A delivery is checked against `X-Hub-Signature-256` and read into a [`ForgeEvent`]:
//!
//! - merges, closed or reopened pull requests, deleted branches and repository visibility changes are dispatched to
//!   the domain as `forge::events`, once per linked project;
//! - installation changes attach or detach the App's installation on linked projects, so checks stop without errors,
//!   and recheck the access of the people whose memberships those organizations' repositories decide;
//! - a renamed or transferred repository, or a renamed account the App is installed on (`installation_target`), moves
//!   its links' URLs (links match by GitHub's repository ID; calls to GitHub use it too);
//! - membership changes (collaborators, teams, organization members) recheck the people they name ([`RecheckAccess`]);
//! - a GitHub Actions run that was cancelled, failed or timed out closes the builds it was still sending.
//!
//! Every event is safe to receive twice. GitLab's project hooks come with the self-managed instances' port.

use std::collections::{HashMap, HashSet};

use hmac::{Hmac, Mac};
use laravel::db;
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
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
        /// The pull request's head commit, when the delivery names it.
        head_sha: Option<String>,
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
    /// Renamed or transferred: the same repository (by ID) at a new URL, for the installation that sent it.
    Moved {
        repository: Repository,
        installation: String,
    },
    /// The account an installation is on was renamed (an `installation_target` delivery, action `renamed`): its
    /// repositories' URLs follow. GitHub sends no per-repository `renamed` delivery for an organization's rename.
    AccountRenamed {
        installation: String,
        from: String,
        to: String,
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

/// Whether a string is a GitHub account login (letters, digits and dashes), safe to put in a URL.
pub(crate) fn login(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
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
                head_sha: pr["head"]["sha"].as_str().map(str::to_string),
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
            Some(repository) if repository.id.is_some() => match installation {
                Some(installation) => ForgeEvent::Moved { repository, installation },
                None => ForgeEvent::Ignored,
            },
            _ => ForgeEvent::Ignored,
        },
        // The account the App is installed on was renamed: its repositories have new URLs
        ("installation_target", "renamed") => {
            match (installation, event["changes"]["login"]["from"].as_str(), event["account"]["login"].as_str()) {
                (Some(installation), Some(from), Some(to)) if login(from) && login(to) => {
                    ForgeEvent::AccountRenamed { installation, from: from.to_string(), to: to.to_string() }
                }
                _ => ForgeEvent::Ignored,
            }
        }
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
             WHERE forge = 'github' AND repository_id IS NULL AND lower(repository_url) = {url} AND deleted_at IS NULL"
        )
        .update()
        .await?;
    }
    let rows = db::query!(
        "SELECT id, organization_id, forge_installation FROM projects \
         WHERE forge = 'github' AND deleted_at IS NULL AND ( \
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
         WHERE p.forge = 'github' AND p.repository_id IS NULL AND lower(p.repository_url) = r.url \
           AND p.deleted_at IS NULL"
    )
    .update()
    .await?;
    let rows = db::query!(
        "WITH r AS (SELECT * FROM jsonb_to_recordset({list}::jsonb) AS x(id text, url text)) \
         SELECT DISTINCT p.id, p.organization_id, p.forge_installation FROM projects p JOIN r ON p.forge = 'github' \
           AND p.deleted_at IS NULL \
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

/// The most delivery bytes one process holds before checking their signatures, in megabytes: a request takes a
/// megabyte of it for each megabyte of body as it arrives, not for what it declares, so a request that sends slowly
/// holds only what it has sent. Requests from outside GitHub's hook addresses ([`from_github`]) share a small budget of
/// their own, so they can't use up GitHub's. A request that waits more than [`BODY_WAIT_SECONDS`] for room gets a 503.
pub const IN_FLIGHT_BODY_MB: u32 = 100;
pub const OUTSIDE_GITHUB_BODY_MB: u32 = 8;
const BODY_WAIT_SECONDS: u64 = 5;

/// Bodies must arrive at least this fast (bytes a second) once started, after a few seconds' grace: a request that
/// dribbles its body is cut off with a 408 instead of holding its share for the 30-second request limit.
pub const MIN_BODY_RATE: usize = 1024 * 1024;
const BODY_GRACE_SECONDS: u64 = 5;

fn body_budget(outside: bool) -> &'static tokio::sync::Semaphore {
    static GITHUB: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    static OUTSIDE: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    if outside {
        OUTSIDE.get_or_init(|| tokio::sync::Semaphore::new(OUTSIDE_GITHUB_BODY_MB as usize))
    } else {
        GITHUB.get_or_init(|| tokio::sync::Semaphore::new(IN_FLIGHT_BODY_MB as usize))
    }
}

/// Why a body couldn't be read.
enum BodyError {
    TooLarge,
    TooSlow,
    Busy,
}

/// Read a delivery's body, taking a megabyte of the budget for each megabyte as it arrives, within a deadline from its
/// declared size at [`MIN_BODY_RATE`]. The budget is given back when the returned permits are dropped.
async fn read_body(
    body: axum::body::Body,
    declared: Option<usize>,
    outside: bool,
) -> Result<(Vec<u8>, Vec<tokio::sync::SemaphorePermit<'static>>), BodyError> {
    use laravel::stream::StreamExt;
    use std::time::{Duration, Instant};
    const MB_BYTES: usize = 1024 * 1024;
    let budget = body_budget(outside);
    let size = declared.unwrap_or(MAX_BODY);
    let deadline =
        Instant::now() + Duration::from_secs(BODY_GRACE_SECONDS) + Duration::from_secs((size / MIN_BODY_RATE) as u64);
    let mut buf: Vec<u8> = Vec::with_capacity(size.min(MB_BYTES));
    let mut held: Vec<tokio::sync::SemaphorePermit<'static>> = Vec::new();
    let mut stream = body.into_data_stream();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let chunk = match tokio::time::timeout(left, stream.next()).await {
            Err(_) => return Err(BodyError::TooSlow),
            Ok(None) => break,
            Ok(Some(Err(_))) => return Err(BodyError::TooLarge),
            Ok(Some(Ok(chunk))) => chunk,
        };
        if buf.len() + chunk.len() > MAX_BODY {
            return Err(BodyError::TooLarge);
        }
        buf.extend_from_slice(&chunk);
        while held.len() < buf.len().div_ceil(MB_BYTES) {
            let wait = Duration::from_secs(BODY_WAIT_SECONDS).min(deadline.saturating_duration_since(Instant::now()));
            match tokio::time::timeout(wait, budget.acquire()).await {
                Ok(Ok(permit)) => held.push(permit),
                _ => return Err(BodyError::Busy),
            }
        }
    }
    Ok((buf, held))
}

/// [`read_body`] for tests: the body's length, or why it couldn't be read (`too large`, `too slow`, `busy`).
///
/// # Errors
/// That.
pub async fn read_delivery_body(
    body: axum::body::Body,
    declared: Option<usize>,
    outside: bool,
) -> Result<usize, &'static str> {
    match read_body(body, declared, outside).await {
        Ok((body, _)) => Ok(body.len()),
        Err(BodyError::TooLarge) => Err("too large"),
        Err(BodyError::TooSlow) => Err("too slow"),
        Err(BodyError::Busy) => Err("busy"),
    }
}

/// The cache key of GitHub's webhook source addresses (`hooks` in `GET /meta`), refreshed hourly
/// ([`RefreshGithubHookAddresses`]).
const HOOK_ADDRESSES: &str = "github:hook-addresses";

/// Whether an address is one of GitHub's webhook sources. `true` while the list isn't known yet (a new server, a
/// development one), so nothing is refused for want of it; `false` when the cache store can't be read. The address is the request's as the trusted proxies resolve
/// it (`VISUALCI_TRUSTED_PROXIES`: behind Cloudflare's tunnel and Envoy, the client Cloudflare names), which a client
/// can't choose by sending headers.
pub async fn from_github(ip: std::net::IpAddr) -> bool {
    match laravel::cache::get::<Vec<String>>(HOOK_ADDRESSES).await {
        Ok(Some(ranges)) => ranges.is_empty() || ranges.iter().any(|r| in_range(ip, r)),
        Ok(None) => true,
        // The cache store failing: the small budget, not GitHub's
        Err(e) => {
            tracing::warn!(error = %e, "GitHub's hook addresses couldn't be read: treating the request as from outside");
            false
        }
    }
}

/// Whether `ip` is in a CIDR range (`192.30.252.0/22`, `2a0a:a440::/29`).
#[must_use]
pub fn in_range(ip: std::net::IpAddr, range: &str) -> bool {
    use std::net::IpAddr;
    let (base, bits) = range.split_once('/').unwrap_or((range, ""));
    let Ok(base) = base.parse::<IpAddr>() else { return false };
    match (ip.to_canonical(), base) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let bits: u32 = bits.parse().unwrap_or(32).min(32);
            let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
            (u32::from(a) & mask) == (u32::from(b) & mask)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let bits: u32 = bits.parse().unwrap_or(128).min(128);
            let mask = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
            (u128::from(a) & mask) == (u128::from(b) & mask)
        }
        _ => false,
    }
}

/// Read GitHub's webhook source addresses (`GET /meta`, `hooks`) into the cache store for [`from_github`], with when
/// they were read (`/status` reports `github_hook_addresses_seconds`, so a refresh that keeps failing alerts). Scheduled
/// every five minutes, it reads them when they're missing (a new server: within five minutes of starting) or an hour
/// old.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RefreshGithubHookAddresses;

#[job]
impl RefreshGithubHookAddresses {
    async fn handle(self) -> laravel::Result<()> {
        use laravel::time::ToSpan;
        let read_at: Option<i64> = laravel::cache::get("github:hook-addresses-at").await.ok().flatten();
        let fresh = read_at.is_some_and(|at| laravel::now().timestamp().as_second() - at < 3600);
        if fresh && laravel::cache::get::<Vec<String>>(HOOK_ADDRESSES).await.ok().flatten().is_some() {
            return Ok(());
        }
        let meta = super::calls::in_job("RefreshGithubHookAddresses", async {
            laravel::http::client::get(format!("{}/meta", super::github_api()))
                .header("accept", "application/vnd.github+json")
                .header("user-agent", "visualci")
                .await
        })
        .await?;
        if !meta.successful() {
            return Err(laravel::Error::msg(format!("GitHub /meta: HTTP {}", meta.status())));
        }
        let body: Value = meta.json()?;
        let hooks: Vec<String> = body["hooks"]
            .as_array()
            .map(|l| l.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        if hooks.is_empty() {
            return Err(laravel::Error::msg("GitHub /meta lists no hook addresses"));
        }
        laravel::cache::put(HOOK_ADDRESSES, hooks, 7.days()).await?;
        laravel::cache::put("github:hook-addresses-at", laravel::now().timestamp().as_second(), 7.days()).await?;
        Ok(())
    }
}

#[schedule::tasks]
fn hook_addresses(schedule: &mut Schedule) {
    schedule.job(RefreshGithubHookAddresses).every_five_minutes().without_overlapping();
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

/// Who has claimed an installation: paid when the organization it's set up for is on a paid plan; free when it's set up
/// for one on the free plan, or only projects link through it. Only the organization it's set up for decides the plan,
/// so linking a project of a paid organization through someone else's installation doesn't lift it.
///
/// # Errors
/// On a database error.
pub async fn claim(installation: &str) -> laravel::Result<Claim> {
    let id = installation.to_string();
    let best: Option<i32> = db::query!(
        "SELECT CASE \
           WHEN EXISTS (SELECT 1 FROM github_installations g JOIN organizations o ON o.id = g.organization_id \
             WHERE g.installation_id = {id} AND o.plan IN ('team', 'staff')) THEN 2 \
           WHEN EXISTS (SELECT 1 FROM github_installations WHERE installation_id = {id} AND organization_id IS NOT NULL) \
             OR EXISTS (SELECT 1 FROM projects \
               WHERE forge = 'github' AND forge_installation = {id} AND deleted_at IS NULL) THEN 1 \
           ELSE 0 END"
    )
    .scalar()
    .await?;
    Ok(match best.unwrap_or(0) {
        0 => Claim::Unclaimed,
        1 => Claim::Free,
        _ => Claim::Paid,
    })
}

/// Whether a paid organization has a project linked through an installation. Its limits stay those of the organization
/// it's set up for ([`claim`]), but a paying customer's deliveries through it are never left unredelivered: past its
/// store's cap it answers 503 (redelivered), not 507, and its failures aren't held to a free installation's queue cap.
///
/// # Errors
/// On a database error.
pub async fn paid_project_linked(installation: &str) -> laravel::Result<bool> {
    let id = installation.to_string();
    let found: Option<bool> = db::query!(
        "SELECT EXISTS (SELECT 1 FROM projects p JOIN organizations o ON o.id = p.organization_id \
           WHERE p.forge = 'github' AND p.forge_installation = {id} AND p.deleted_at IS NULL \
             AND o.plan IN ('team', 'staff'))"
    )
    .scalar()
    .await?;
    Ok(found.unwrap_or(false))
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

/// Whether a delivery may be acted on now ([`claim_delivery`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryClaim {
    /// Claimed for acting on (new, or taking over one abandoned mid-way), with the claim's owner token, which
    /// [`finish_delivery`] and [`release_delivery`] need.
    Claimed(String),
    /// Acted on already: a duplicate.
    Done,
    /// Being acted on right now by another request or worker.
    InProgress,
}

/// How long a claim stays `processing` before another delivery of the same GUID may take it over: past the 30-second
/// request limit and the drain's own limit on acting on one ([`super::deliveries::PROCESS_SECONDS`]), so a claim older
/// than this was abandoned (a request cut off, a panic, a worker gone).
pub const CLAIM_TAKEOVER_SECONDS: i64 = 120;

/// Claim a claimed installation's delivery (by `X-GitHub-Delivery`) for acting on, so one GitHub sends twice (such as
/// a redelivery of one that ran past its 10-second wait) is acted on once. Only a delivery acted on to the end
/// ([`finish_delivery`]) counts as a duplicate; one still `processing` after [`CLAIM_TAKEOVER_SECONDS`] is taken over,
/// with a new owner token. A delivery without a GUID is always claimed. Kept three days (the redelivery check prunes
/// them).
///
/// # Errors
/// On a database error.
pub async fn claim_delivery(delivery: &str) -> laravel::Result<DeliveryClaim> {
    let owner = laravel::str::random(32);
    if delivery.is_empty() {
        return Ok(DeliveryClaim::Claimed(owner));
    }
    let guid = delivery.to_string();
    let claimed = db::query!(
        "INSERT INTO webhook_deliveries_seen (delivery, owner) VALUES ({guid}, {owner}) \
         ON CONFLICT (delivery) DO UPDATE SET owner = EXCLUDED.owner, started_at = now(), seen_at = now() \
         WHERE webhook_deliveries_seen.state = 'processing' \
           AND webhook_deliveries_seen.started_at < now() - {CLAIM_TAKEOVER_SECONDS} * interval '1 second'"
    )
    .insert()
    .await?;
    if claimed.rows_affected() > 0 {
        return Ok(DeliveryClaim::Claimed(owner));
    }
    let state: Option<String> =
        db::query!("SELECT state FROM webhook_deliveries_seen WHERE delivery = {guid}").scalar().await?;
    Ok(if state.as_deref() == Some("done") { DeliveryClaim::Done } else { DeliveryClaim::InProgress })
}

/// Mark a delivery acted on to the end, if `owner`'s claim still holds it: from now on it's a duplicate.
///
/// # Errors
/// On a database error.
pub async fn finish_delivery(delivery: &str, owner: &str) -> laravel::Result<()> {
    if delivery.is_empty() {
        return Ok(());
    }
    let (guid, owner) = (delivery.to_string(), owner.to_string());
    db::query!(
        "UPDATE webhook_deliveries_seen SET state = 'done', seen_at = now() WHERE delivery = {guid} AND owner = {owner}"
    )
    .update()
    .await?;
    Ok(())
}

/// Let `owner`'s claim on a delivery go after acting on it failed, so GitHub's redelivery of it is acted on. A claim
/// taken over meanwhile (another owner) is left alone. (One abandoned without this is taken over after
/// [`CLAIM_TAKEOVER_SECONDS`].)
///
/// # Errors
/// On a database error.
pub async fn release_delivery(delivery: &str, owner: &str) -> laravel::Result<()> {
    if delivery.is_empty() {
        return Ok(());
    }
    let (guid, owner) = (delivery.to_string(), owner.to_string());
    db::query!(
        "DELETE FROM webhook_deliveries_seen WHERE delivery = {guid} AND owner = {owner} AND state = 'processing'"
    )
    .delete()
    .await?;
    Ok(())
}

/// `POST /webhooks/github`. The signature is checked before anything else: a missing or malformed one before the body
/// is read (each body read holds a share of [`IN_FLIGHT_BODY_MB`] as it arrives), a wrong one before the body is parsed, and neither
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
    let declared = header("content-length").parse::<usize>().ok();
    if declared.is_some_and(|n| n > MAX_BODY) {
        return Err(laravel::abort_with(413, "a delivery is at most 25 MB"));
    }
    let outside = !from_github(request.ip()).await;
    let busy =
        || Ok(laravel::http::Response::new("busy: try again shortly").with_status(503).with_header("retry-after", "5"));
    let (body, permits) = match read_body(request.into_http().into_body(), declared, outside).await {
        Ok(read) => read,
        Err(BodyError::TooLarge) => return Err(laravel::abort_with(413, "a delivery is at most 25 MB")),
        Err(BodyError::TooSlow) => return Err(laravel::abort_with(408, "the delivery's body arrived too slowly")),
        Err(BodyError::Busy) => return busy(),
    };
    if !signed(&secret, &signature, &body) {
        return Err(laravel::abort_with(401, "bad signature"));
    }
    let event: Value = serde_json::from_slice(&body).map_err(|e| laravel::abort_with(400, e.to_string()))?;
    drop(permits);
    let installation = event["installation"]["id"].as_i64().map(|i| i.to_string());
    let claim = match &installation {
        Some(id) => claim(id).await?,
        // GitHub App deliveries name their installation; the few that don't (a ping) count against the total
        None => Claim::Free,
    };
    let keep = |status: u16, outcome: Value| Ok(laravel::http::Response::new(Json(outcome)).with_status(status));
    if let Some(id) = installation.as_deref().filter(|_| claim.claimed())
        && super::deliveries::has_deferred(id).await?
    {
        let (status, outcome) = super::deliveries::defer(&limits, claim, id, &delivery, &kind, &body).await?;
        return keep(status, outcome);
    }
    if admit(&limits, &kind, installation.as_deref(), claim).await == Admission::Over {
        if let Some(id) = installation.as_deref().filter(|_| claim.claimed()) {
            let (status, outcome) = super::deliveries::defer(&limits, claim, id, &delivery, &kind, &body).await?;
            return keep(status, outcome);
        }
        log_dropped(installation.as_deref(), &kind, &delivery);
        return keep(202, json!({ "dropped": "over the limit" }));
    }
    let dedupe = installation.is_some() && claim.claimed();
    let mut owner = None;
    if dedupe {
        match claim_delivery(&delivery).await? {
            DeliveryClaim::Claimed(token) => owner = Some(token),
            DeliveryClaim::Done => return keep(200, json!({ "duplicate": "acted on already" })),
            // Not a 2xx: if the other one never finishes, GitHub's log shows this attempt failed, and the redelivery
            // check sends it again once the claim can be taken over
            DeliveryClaim::InProgress => {
                return keep(409, json!({ "in_progress": "this delivery is being acted on now" }));
            }
        }
    }
    let outcome = match process(&app, &kind, &event, claim.claimed()).await {
        Ok(outcome) => outcome,
        Err(e) => {
            if let Some(owner) = &owner {
                release_delivery(&delivery, owner).await?;
            }
            return Err(e);
        }
    };
    if let Some(owner) = &owner {
        finish_delivery(&delivery, owner).await?;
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
        ForgeEvent::Merged { repository, head, base, merge_commit, head_sha } => {
            let projects = linked(&repository).await?;
            for p in &projects {
                PullRequestMerged {
                    project_id: p.id,
                    head: head.clone(),
                    base: base.clone(),
                    merge_commit: merge_commit.clone(),
                    head_sha: head_sha.clone(),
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
        ForgeEvent::Moved { repository, installation } => {
            // Only links through the installation that sent it, as the hourly sync: another installation's link to
            // the same repository ID may not cover its new owner
            let (id, url) = (repository.id.clone(), repository.url.clone());
            let moved = db::query!(
                "UPDATE projects SET repository_url = {url}, updated_at = now() \
                 WHERE forge = 'github' AND repository_id = {id} AND forge_installation = {installation} \
                   AND repository_url IS DISTINCT FROM {url}"
            )
            .update()
            .await?;
            json!({ "moved": moved })
        }
        ForgeEvent::AccountRenamed { installation, from, to } => {
            match account_renamed(app, &installation, &from, &to).await? {
                Some(moved) => json!({ "moved": moved, "installation": "renamed" }),
                None => json!({ "moved": 0, "installation": "stale" }),
            }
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
                "SELECT DISTINCT organization_id FROM projects \
                 WHERE forge = 'github' AND forge_installation = {installation} AND deleted_at IS NULL"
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

/// The account an installation is on was renamed from `from` to `to`: the installation's login, its linked projects'
/// URLs under the old login (any case) and the repository picker's cached names move to the new one. Links match by
/// repository ID, so this only keeps URLs, checks' paths and what people see current; the hourly sync would follow it
/// too ([`super::sync`]). Returns how many projects moved, or `None` for a stale delivery, which changes nothing.
///
/// A delivery can arrive late (the recovery job redelivers missed ones), after a newer rename: a late `acme→beta` after
/// `beta→acme` would move everything back to `beta`, and its logins can't tell it from a new rename. So GitHub is asked
/// what the account is called now (one call), and only a rename to that name is applied. Once GitHub has confirmed it,
/// the installation's login becomes GitHub's, whatever VisualCI had stored, and URLs move from both `from` and the
/// login VisualCI had: after quick renames (`acme→beta→gamma`, both delivered once GitHub says `gamma`, so the first is
/// ignored as stale) or a lost delivery, VisualCI still reads `acme` while this delivery says `beta`.
///
/// # Errors
/// When GitHub can't be asked (the delivery fails, so it's redelivered), or on a database error.
pub async fn account_renamed(
    app: &GithubApp,
    installation: &str,
    from: &str,
    to: &str,
) -> laravel::Result<Option<u64>> {
    let now = github_app::installation(app, installation).await?;
    let Some(current) = now
        .as_ref()
        .and_then(|i| i["account"]["login"].as_str())
        .filter(|c| c.eq_ignore_ascii_case(to) && login(c))
        .map(str::to_string)
    else {
        tracing::info!(installation, from, to, "a stale installation_target rename: ignored");
        return Ok(None);
    };
    let id = installation.to_string();
    let from = from.to_lowercase();
    let stored: Option<String> =
        db::query!("SELECT account_login FROM github_installations WHERE installation_id = {id}").scalar().await?;
    // The login VisualCI had, when there's a row: its URLs are under it if a delivery before this one was missed
    let old = stored.map_or_else(|| from.clone(), |l| l.to_lowercase());
    db::query!(
        "UPDATE github_installations SET account_login = {current}, updated_at = now() \
         WHERE installation_id = {id} AND account_login IS DISTINCT FROM {current}"
    )
    .update()
    .await?;
    let moved = db::query!(
        "UPDATE projects \
           SET repository_url = 'https://github.com/' || {current} || '/' || split_part(repository_url, '/', 5), \
           updated_at = now() \
         WHERE forge = 'github' AND forge_installation = {id} AND deleted_at IS NULL \
           AND split_part(repository_url, '/', 3) = 'github.com' \
           AND lower(split_part(repository_url, '/', 4)) IN ({from}, {old}) \
           AND split_part(repository_url, '/', 4) <> {current}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE user_repositories SET full_name = {current} || '/' || split_part(full_name, '/', 2) \
         WHERE installation_id = {id} AND lower(split_part(full_name, '/', 1)) IN ({from}, {old}) \
           AND split_part(full_name, '/', 1) <> {current}"
    )
    .update()
    .await?;
    Ok(Some(moved))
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
    /// (GitHub repository ID, installation) -> its `owner/name` now, which the hourly sync gives that installation's
    /// links whose URL went stale. Only repositories whose collaborators the installation could list.
    pub paths: HashMap<(String, String), String>,
    /// Every linked project as it was read before GitHub was asked.
    pub links: Vec<Link>,
}

/// A linked project's repository, installation and URL when [`reach`] read them.
#[derive(Debug)]
pub struct Link {
    pub project_id: i64,
    pub repository_id: String,
    pub installation: String,
    pub url: Option<String>,
}

/// List every linked repository's collaborators once: one installation token per installation, each repository's
/// path looked up by GitHub's ID so a rename can't mislead it, [`REACH_CALLS`] repositories at a time (one after another,
/// 148 calls took the hourly sync past its minute: VISUALCI-PROD-SERVER-B). A repository the installation can't see
/// any more, or whose collaborators it can't list (403 or 404), gives nobody anything.
///
/// # Errors
/// When GitHub can't answer for some repository (a partial answer would drop people), when its rate limit is low, or
/// on a database error.
pub async fn reach(app: &GithubApp) -> laravel::Result<Reach> {
    use futures_util::{StreamExt, TryStreamExt};
    // Each link's URL as it is before GitHub is asked, so the sync only replaces a URL nothing changed meanwhile
    let rows = db::query!(
        "SELECT id, repository_id, forge_installation, repository_url FROM projects \
         WHERE forge = 'github' AND repository_id IS NOT NULL AND forge_installation IS NOT NULL AND deleted_at IS NULL \
         ORDER BY repository_id, forge_installation, id"
    )
    .select()
    .await?;
    let mut tokens: HashMap<String, String> = HashMap::new();
    let mut reach = Reach::default();
    let mut asks = Vec::new();
    for r in rows {
        let (repository_id, installation): (String, String) =
            (r.try_get("repository_id")?, r.try_get("forge_installation")?);
        let url = r.try_get("repository_url")?;
        reach.links.push(Link {
            project_id: r.try_get("id")?,
            repository_id: repository_id.clone(),
            installation: installation.clone(),
            url,
        });
        if asks.iter().any(|(r, i, _)| *r == repository_id && *i == installation) {
            continue;
        }
        if !tokens.contains_key(&installation) {
            tokens.insert(installation.clone(), github_app::installation_token(app, &installation).await?);
        }
        asks.push((repository_id, installation.clone(), tokens[&installation].clone()));
    }
    // Each repository's path and collaborators, in the order asked
    let answers: Vec<_> =
        futures_util::stream::iter(asks.into_iter().map(|(repository_id, installation, token)| async move {
            let Some(path) = github_app::repository_path(&token, &repository_id).await? else { return Ok(None) };
            let Some(repository) = Repository::parse(&path) else { return Ok(None) };
            let repository = repository.with_id(Some(repository_id.clone()));
            let collaborators = github_app::collaborators(&token, &repository.github_api_path()).await?;
            Ok::<_, laravel::Error>(Some((repository_id, installation, path, repository, collaborators)))
        }))
        .buffered(REACH_CALLS)
        .try_collect()
        .await?;
    for (repository_id, installation, path, repository, collaborators) in answers.into_iter().flatten() {
        // A repository this installation can read the name of but not the collaborators (a public one transferred to
        // an account it doesn't cover) is unseen: its links are unlinked, and its new path isn't followed, so no
        // project is pointed at an owner its installation doesn't cover
        let Some(collaborators) = collaborators else {
            tracing::info!(repository_id, installation, "the installation can't list its collaborators: unseen");
            continue;
        };
        reach.paths.insert((repository_id.clone(), installation), path);
        let people = reach.repositories.entry(repository_id).or_default();
        for (person, permission) in collaborators {
            people.insert(person.clone(), permission);
            reach.people.entry(person).or_default().push((repository.clone(), permission));
        }
    }
    Ok(reach)
}

/// How many repositories [`reach`] asks GitHub about at once: well inside its secondary rate limit on concurrent
/// requests.
const REACH_CALLS: usize = 6;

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
