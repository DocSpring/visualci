//! Who may send webhook deliveries: GitHub's and gitlab.com's published addresses. A delivery from anywhere else is
//! refused with a 403 before its body is read, so a client of an attacker's own can't stall the body budgets
//! ([`super::webhook_body`]) with slow bodies. Production's 24,506 GitHub deliveries over 24 hours on 10 Dec 2026 all
//! came from GitHub's addresses.
//!
//! The address is the request's as the trusted proxies resolve it (`VISUALCI_TRUSTED_PROXIES`: behind Cloudflare's
//! tunnel and Envoy, the client Cloudflare names), which a client can't choose by sending headers. Nothing is refused
//! without a list known to be current:
//! - GitHub's comes from `GET /meta` ([`super::webhooks::RefreshGithubHookAddresses`], hourly). Missing, nothing is
//!   refused; over [`GITHUB_REFUSE_SECONDS`] old, a sender outside it is read within the outside budget instead.
//! - gitlab.com publishes no list to read: `VISUALCI_GITLAB_HOOK_ADDRESSES` holds it, used only for projects whose
//!   repository is on gitlab.com (a GitLab of one's own sends from wherever it runs).
//! - A private or loopback address means a proxy in front isn't in `VISUALCI_TRUSTED_PROXIES` (production's untrusted
//!   render node), so every request would look alike: never refused, read within the outside budget, and logged as an
//!   error naming the proxy, which alerts.
//!
//! When a forge starts sending from somewhere new, its deliveries are refused and none is accepted. [`suspect`] names a
//! forge whose last full hour had refused deliveries that looked real and none accepted; `/status` reports it
//! (`webhook_addresses_suspect`), and Gatus alerts.

use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};

/// How old GitHub's hook addresses may be and still refuse a sender outside them. Past this the refresh has failed for
/// a day (`/status` has alerted since two hours), GitHub may have added addresses the list lacks, and a sender outside
/// it is read within the outside budget instead of refused.
pub const GITHUB_REFUSE_SECONDS: i64 = 24 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Forge {
    Github,
    Gitlab,
}

impl Forge {
    const ALL: [Forge; 2] = [Forge::Github, Forge::Gitlab];

    pub fn name(self) -> &'static str {
        match self {
            Forge::Github => "github",
            Forge::Gitlab => "gitlab",
        }
    }
}

/// Where a delivery comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sender {
    /// The forge's addresses, or anywhere while they aren't known: GitHub's budget, for GitHub.
    Forge,
    /// Outside them, but not refused (GitHub's list is stale or unreadable, or a proxy isn't trusted): the outside
    /// budget, within the sender's share.
    Outside,
    /// Outside a current list: refused with a 403, before the body is read.
    Refused,
}

/// This process's refusals and requests from an untrusted proxy, each forge's (`/metrics`).
static REFUSED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static UNTRUSTED_PROXY: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Where a delivery to `/webhooks/github` from `ip` comes from.
pub async fn github(ip: IpAddr) -> Sender {
    let ranges = match laravel::cache::get::<Vec<String>>(super::webhooks::HOOK_ADDRESSES).await {
        Ok(Some(ranges)) if !ranges.is_empty() => ranges,
        Ok(_) => return Sender::Forge,
        // The cache store failing: the small budget, and nothing refused
        Err(e) => {
            tracing::warn!(error = %e, "GitHub's hook addresses couldn't be read: treating the request as from outside");
            return Sender::Outside;
        }
    };
    let read_at: Option<i64> = laravel::cache::get(super::webhooks::HOOK_ADDRESSES_AT).await.ok().flatten();
    let current = read_at.is_some_and(|at| laravel::now().timestamp().as_second() - at < GITHUB_REFUSE_SECONDS);
    classify(Forge::Github, ip, &ranges, current)
}

/// Where a delivery to `/webhooks/gitlab/…` from `ip` comes from, for a project linked to `repository_url`: refused
/// outside `VISUALCI_GITLAB_HOOK_ADDRESSES` only when the repository is on gitlab.com. Another GitLab's projects (a
/// self-hosted `VISUALCI_GITLAB_URL`, or an organization's own instance) are never refused: it sends from wherever
/// it runs.
pub fn gitlab(ip: IpAddr, repository_url: Option<&str>) -> Sender {
    let on_gitlab_com = repository_url.is_some_and(|url| {
        let url = url.to_ascii_lowercase();
        url.strip_prefix("https://gitlab.com/").is_some_and(|path| !path.is_empty())
    });
    let config = laravel::config();
    let Some(gitlab) = config.get::<crate::config::Gitlab>() else { return Sender::Forge };
    let ranges: Vec<String> =
        gitlab.hook_addresses.iter().map(|r| r.trim().to_owned()).filter(|r| !r.is_empty()).collect();
    if !on_gitlab_com || ranges.is_empty() {
        return Sender::Forge;
    }
    classify(Forge::Gitlab, ip, &ranges, true)
}

fn classify(forge: Forge, ip: IpAddr, ranges: &[String], refusing: bool) -> Sender {
    if ranges.iter().any(|r| super::webhooks::in_range(ip, r)) {
        return Sender::Forge;
    }
    if private(ip) {
        UNTRUSTED_PROXY[forge as usize].fetch_add(1, Ordering::Relaxed);
        tracing::error!(
            forge = forge.name(),
            proxy = %ip,
            "a webhook delivery came through {ip}, a proxy not in VISUALCI_TRUSTED_PROXIES: read within the outside \
             budget, never refused, since every request looks alike from there"
        );
        return Sender::Outside;
    }
    if refusing { Sender::Refused } else { Sender::Outside }
}

/// A private, loopback or link-local address: never a forge's, only a proxy's.
fn private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            v6.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
        }
    }
}

/// Count a refused delivery and log it. `looks_real`: it carried what only the forge's own deliveries carry (GitHub's
/// App id, a project's GitLab secret), so a scanner's request never makes the forge [`suspect`].
pub async fn refused(forge: Forge, ip: IpAddr, looks_real: bool) {
    REFUSED[forge as usize].fetch_add(1, Ordering::Relaxed);
    tracing::warn!(forge = forge.name(), %ip, looks_real, "webhook refused: not from the forge's webhook addresses");
    if looks_real {
        mark(forge, "refused").await;
    }
}

/// Note a delivery from the forge's addresses, for [`suspect`].
pub async fn accepted(forge: Forge) {
    mark(forge, "accepted").await;
}

fn hour() -> i64 {
    laravel::now().timestamp().as_second().div_euclid(3600)
}

fn key(forge: Forge, kind: &str, hour: i64) -> String {
    format!("webhooks:{}:{kind}:{hour}", forge.name())
}

/// Record that the hour had a delivery of `kind`: one insert that does nothing once the hour's key exists. A refusal
/// only counts after what it was checked on already cost as much (GitLab's secret, two queries; GitHub's addresses,
/// two cache reads), so a flood of requests costs the cache store no more than it did.
async fn mark(forge: Forge, kind: &'static str) {
    use laravel::time::ToSpan;
    if let Err(e) = laravel::cache::add(&key(forge, kind, hour()), true, 3.hours()).await {
        tracing::warn!(error = %e, forge = forge.name(), kind, "webhook senders: the hour's mark wasn't stored");
    }
}

/// The forges whose last full hour had refused deliveries that looked real and none accepted: their addresses have
/// probably changed (`/status` `webhook_addresses_suspect`).
pub async fn suspect() -> Vec<&'static str> {
    let last = hour() - 1;
    let mut out = Vec::new();
    for forge in Forge::ALL {
        let marked =
            async |kind| laravel::cache::get::<bool>(&key(forge, kind, last)).await.ok().flatten() == Some(true);
        if marked("refused").await && !marked("accepted").await {
            out.push(forge.name());
        }
    }
    out
}

/// This process's counts, in Prometheus's text format (`/metrics`), each metric's samples together.
pub fn metrics() -> String {
    let mut out = String::new();
    for (metric, counts) in
        [("visualci_webhooks_refused_total", &REFUSED), ("visualci_webhooks_untrusted_proxy_total", &UNTRUSTED_PROXY)]
    {
        out.push_str(&format!("# TYPE {metric} counter\n"));
        for forge in Forge::ALL {
            let n = counts[forge as usize].load(Ordering::Relaxed);
            out.push_str(&format!("{metric}{{forge=\"{}\"}} {n}\n", forge.name()));
        }
    }
    out
}
