//! Who may send webhook deliveries: GitHub's and gitlab.com's published addresses. A delivery from anywhere else is
//! refused with a 403 before its body is read, so a client of an attacker's own can't stall the body budgets
//! ([`super::webhook_body`]) with slow bodies. Production's 24,506 GitHub deliveries over 24 hours on 10 Dec 2026 all
//! came from GitHub's addresses.
//!
//! The address is the request's as the trusted proxies resolve it (`VISUALCI_TRUSTED_PROXIES`: behind Cloudflare's
//! tunnel and Envoy, the client Cloudflare names), which a client can't choose by sending headers. Nothing is refused
//! without a list known to be current:
//! - GitHub's comes from `GET /meta` ([`super::webhooks::RefreshGithubHookAddresses`], hourly). Missing, or over
//!   [`GITHUB_REFUSE_SECONDS`] old, every sender outside it is read within the outside budget instead of refused.
//! - gitlab.com publishes no list to read: `VISUALCI_GITLAB_HOOK_ADDRESSES` holds it, used only for projects whose
//!   repository is on gitlab.com (a GitLab of one's own sends from wherever it runs).
//! - A request with more than one `X-Forwarded-For` header line could have chosen its own address, if a proxy
//!   appended the client to the first line and not the last: it never counts as the forge's.
//! - A private or loopback address means a proxy in front isn't in `VISUALCI_TRUSTED_PROXIES` (production's untrusted
//!   render node), so every request would look alike: never refused, read within the outside budget, and logged as an
//!   error naming the proxy, which alerts.
//!
//! When a forge starts sending from somewhere new, its deliveries are refused and none is accepted. [`suspect`] names a
//! forge whose last full hour refused [`REPEATS`] deliveries that looked real from one network (a /24, or a /48) and
//! accepted none; `/status` reports it (`webhook_addresses_suspect`), and Gatus alerts.

use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};

/// Whether `ip` is in a CIDR range (`192.30.252.0/22`, `2a0a:a440::/29`).
#[must_use]
pub fn in_range(ip: IpAddr, range: &str) -> bool {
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

/// How old GitHub's hook addresses may be and still refuse a sender outside them. Past this the refresh has failed for
/// a day (`/status` has alerted since two hours), GitHub may have added addresses the list lacks, and a sender outside
/// it is read within the outside budget instead of refused.
pub const GITHUB_REFUSE_SECONDS: i64 = 24 * 3600;

/// How many refused deliveries that looked real, from one /24 (or /48) in an hour, make a forge [`suspect`]: a forge
/// that moved sends many from its new addresses, while one stranger who copied a delivery's headers sends a few.
pub const REPEATS: i64 = 5;

/// GitHub's webhook events a delivery for this App can carry (the App's subscriptions, and those GitHub always sends).
const GITHUB_EVENTS: &[&str] = &[
    "ping",
    "installation",
    "installation_repositories",
    "installation_target",
    "github_app_authorization",
    "meta",
    "pull_request",
    "pull_request_review",
    "push",
    "create",
    "delete",
    "repository",
    "organization",
    "member",
    "membership",
    "team",
    "team_add",
    "public",
    "check_suite",
    "check_run",
    "merge_group",
    "marketplace_purchase",
];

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
    /// The forge's addresses (and, for another GitLab than gitlab.com, anywhere): GitHub's budget, for GitHub.
    Forge,
    /// Outside them, but not refused (GitHub's list is missing, stale or unreadable, or a proxy isn't trusted): the
    /// outside budget, within the sender's share.
    Outside,
    /// Outside a current list: refused with a 403, before the body is read.
    Refused,
}

/// This process's refusals and requests from an untrusted proxy, each forge's (`/metrics`).
static REFUSED: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static UNTRUSTED_PROXY: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// Whether a request came with more than one `X-Forwarded-For` header line. The trusted proxies' resolution reads the
/// lines as one list, which is right only while each proxy appends to the last: one that appended to the first would
/// leave a line the client wrote last, and its address would become `request.ip()`.
#[must_use]
pub fn forwarded_twice(headers: &axum::http::HeaderMap) -> bool {
    headers.get_all("x-forwarded-for").iter().nth(1).is_some()
}

/// Where a delivery to `/webhooks/github` from `ip` comes from (`forwarded_twice`: [`forwarded_twice`]).
pub async fn github(ip: IpAddr, forwarded_twice: bool) -> Sender {
    let ranges = match laravel::cache::get::<Vec<String>>(super::webhooks::HOOK_ADDRESSES).await {
        Ok(Some(ranges)) if !ranges.is_empty() => ranges,
        // Not read yet (a new store): the small budget, and nothing refused, as for a stale list
        Ok(_) => return Sender::Outside,
        // The cache store failing: the small budget, and nothing refused
        Err(e) => {
            tracing::warn!(error = %e, "GitHub's hook addresses couldn't be read: treating the request as from outside");
            return Sender::Outside;
        }
    };
    let read_at: Option<i64> = laravel::cache::get(super::webhooks::HOOK_ADDRESSES_AT).await.ok().flatten();
    let current = read_at.is_some_and(|at| laravel::now().timestamp().as_second() - at < GITHUB_REFUSE_SECONDS);
    classify(Forge::Github, ip, forwarded_twice, &ranges, current)
}

/// Whether a refused GitHub delivery carried what GitHub's own do: this App's id (public, but a scanner doesn't send
/// it), a delivery id that's a UUID, and an event this App receives.
#[must_use]
pub fn github_looks_real(app_id: Option<&str>, target: &str, delivery: &str, event: &str) -> bool {
    app_id.is_some_and(|id| !id.is_empty() && id == target)
        && delivery.parse::<laravel::str::Uuid>().is_ok()
        && GITHUB_EVENTS.contains(&event)
}

/// Whether a GitLab project's repository is on gitlab.com, whatever way its URL is written (`http://`, `www.`,
/// `:443`).
fn on_gitlab_com(repository_url: &str) -> bool {
    super::Repository::parse_gitlab(repository_url).is_some_and(|r| {
        let site = r.site_url().to_owned();
        site == "https://gitlab.com" || site == "https://gitlab.com:443" || site == "http://gitlab.com:443"
    })
}

/// Where a delivery to `/webhooks/gitlab/…` from `ip` comes from, for a project linked to `repository_url`: refused
/// outside `VISUALCI_GITLAB_HOOK_ADDRESSES` only when the repository is on gitlab.com. Another GitLab's projects (a
/// self-hosted `VISUALCI_GITLAB_URL`, or an organization's own instance) are never refused: it sends from wherever
/// it runs.
pub fn gitlab(ip: IpAddr, forwarded_twice: bool, repository_url: Option<&str>) -> Sender {
    let on_gitlab_com = repository_url.is_some_and(on_gitlab_com);
    let config = laravel::config();
    let Some(gitlab) = config.get::<crate::config::Gitlab>() else { return Sender::Forge };
    let ranges: Vec<String> =
        gitlab.hook_addresses.iter().map(|r| r.trim().to_owned()).filter(|r| !r.is_empty()).collect();
    if !on_gitlab_com || ranges.is_empty() {
        return Sender::Forge;
    }
    classify(Forge::Gitlab, ip, forwarded_twice, &ranges, true)
}

fn classify(forge: Forge, ip: IpAddr, forwarded_twice: bool, ranges: &[String], refusing: bool) -> Sender {
    if forwarded_twice {
        tracing::warn!(forge = forge.name(), %ip, "a webhook delivery had two X-Forwarded-For lines: not the forge's");
        return if refusing { Sender::Refused } else { Sender::Outside };
    }
    if ranges.iter().any(|r| in_range(ip, r)) {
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

/// Count a refused delivery and log it. `looks_real`: it carried what the forge's own deliveries carry
/// ([`github_looks_real`], a project's GitLab secret), so a scanner's request never makes the forge [`suspect`]; and
/// only the [`REPEATS`]th from one network in the hour does, so neither does a stranger who copied one delivery.
pub async fn refused(forge: Forge, ip: IpAddr, looks_real: bool) {
    use laravel::time::ToSpan;
    REFUSED[forge as usize].fetch_add(1, Ordering::Relaxed);
    tracing::warn!(forge = forge.name(), %ip, looks_real, "webhook refused: not from the forge's webhook addresses");
    if !looks_real {
        return;
    }
    let counted = format!("{}:{}", key(forge, "refused", hour()), network(ip));
    match laravel::cache::increment_or_add(&counted, 1, 3.hours()).await {
        Ok(n) if n >= REPEATS => mark(forge, "refused").await,
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, forge = forge.name(), "webhook senders: the refusal wasn't counted"),
    }
}

/// The /24 (IPv4) or /48 (IPv6) `ip` is in: one sender's network.
fn network(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            format!("{a}.{b}.{c}.0/24")
        }
        IpAddr::V6(v6) => {
            let [a, b, c, ..] = v6.segments();
            format!("{a:x}:{b:x}:{c:x}::/48")
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_forwarded_lines_are_noticed() {
        let mut headers = axum::http::HeaderMap::new();
        assert!(!forwarded_twice(&headers));
        headers.append("x-forwarded-for", "1.2.3.4, 198.51.100.7".parse().unwrap());
        assert!(!forwarded_twice(&headers));
        headers.append("x-forwarded-for", "140.82.115.1".parse().unwrap());
        assert!(forwarded_twice(&headers));
    }

    #[test]
    fn two_forwarded_lines_never_count_as_the_forge_s() {
        let github = ["140.82.112.0/20".to_string()];
        let from_github: IpAddr = "140.82.115.1".parse().unwrap();
        assert_eq!(classify(Forge::Github, from_github, false, &github, true), Sender::Forge);
        assert_eq!(classify(Forge::Github, from_github, true, &github, true), Sender::Refused);
        assert_eq!(classify(Forge::Github, from_github, true, &github, false), Sender::Outside);
    }

    #[test]
    fn gitlab_com_however_its_url_is_written() {
        for url in [
            "https://gitlab.com/acme/web",
            "https://GitLab.com/acme/web/",
            "http://gitlab.com/acme/web",
            "https://www.gitlab.com/acme/web.git",
            "https://gitlab.com:443/acme/web",
        ] {
            assert!(on_gitlab_com(url), "{url}");
        }
        for url in
            ["https://gitlab.example.com/acme/web", "https://gitlab.com.example.com/acme/web", "https://gitlab.com/"]
        {
            assert!(!on_gitlab_com(url), "{url}");
        }
    }

    #[test]
    fn a_github_delivery_looks_real_with_this_app_s_id_a_uuid_and_a_known_event() {
        let uuid = "5b4c2a10-1d2e-11f0-8a3c-0e4f5a6b7c8d";
        assert!(github_looks_real(Some("4242"), "4242", uuid, "push"));
        assert!(!github_looks_real(Some("4242"), "1", uuid, "push"));
        assert!(!github_looks_real(None, "4242", uuid, "push"));
        assert!(!github_looks_real(Some("4242"), "4242", "d-1", "push"));
        assert!(!github_looks_real(Some("4242"), "4242", uuid, "made_up"));
    }

    #[test]
    fn networks_are_a_24_or_a_48() {
        assert_eq!(network("203.0.113.9".parse().unwrap()), "203.0.113.0/24");
        assert_eq!(network("::ffff:203.0.113.9".parse().unwrap()), "203.0.113.0/24");
        assert_eq!(network("2001:db8:aa:bb::1".parse().unwrap()), "2001:db8:aa::/48");
    }
}
