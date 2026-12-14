//! Known MCP platforms whose users' clients register with the OAuth server from the platform's own servers, so many
//! people share each address (sc-9144). A registration whose every redirect URI is one platform's callback host gets
//! that platform's allowance, as `auth::oauth::limit_registrations` applies it:
//!
//! - from an address in the platform's published egress ranges ([`verified`]): a large count per address;
//! - from any other address: a shared pool per platform host for all such addresses together, with a per-address share,
//!   so an attacker naming a platform's callback host can use up only that pool, never the per-address limits or the
//!   client table quickly.
//!
//! Where the ranges come from:
//!
//! - **Anthropic** (claude.ai, claude.com): no machine-readable list, so [`ANTHROPIC_OUTBOUND`] is a dated constant
//!   from the docs ([`ANTHROPIC_RANGES_SOURCE`], verified [`ANTHROPIC_RANGES_VERIFIED`]); a test fails 90 days after
//!   that date, so someone verifies it again.
//! - **OpenAI** (chatgpt.com): the machine-readable list the docs publish ([`OPENAI_CONNECTORS_URL`], linked from
//!   [`OPENAI_RANGES_SOURCE`]), fetched daily into the cache store by [`RefreshPlatformAddresses`], the last good copy
//!   kept for 30 days, with `VISUALCI_PLATFORM_ADDRESSES_HEARTBEAT_URL`.
//!
//! `VISUALCI_OAUTH_PLATFORM_ADDRESSES` (`host=cidr,cidr;host=…`) replaces a platform's ranges.

use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use serde_json::Value;

use crate::config::Limits;

/// Anthropic's outbound addresses (`Outbound IP addresses`, IPv4), "for example, when making MCP tool calls to external
/// servers", from <https://platform.claude.com/docs/en/api/ip-addresses>, verified on 2026-12-04.
pub const ANTHROPIC_OUTBOUND: &[&str] = &["160.79.104.0/21", "153.61.208.0/20"];
pub const ANTHROPIC_RANGES_SOURCE: &str = "https://platform.claude.com/docs/en/api/ip-addresses";
pub const ANTHROPIC_RANGES_VERIFIED: &str = "2026-12-04";

/// OpenAI's published egress ranges for ChatGPT integrations (plugins, connectors, GPT Actions), linked from
/// <https://developers.openai.com/api/docs/guides/ip-addresses>, which advises fetching them regularly.
pub const OPENAI_CONNECTORS_URL: &str = "https://openai.com/chatgpt-connectors.json";
pub const OPENAI_RANGES_SOURCE: &str = "https://developers.openai.com/api/docs/guides/ip-addresses";

const OPENAI_CACHE: &str = "oauth:platform-addresses:openai";
const OPENAI_CACHE_AT: &str = "oauth:platform-addresses:openai-at";

/// The platform (its configured host, lowercased) whose callback host `host` is (the host itself or a subdomain), if
/// any.
#[must_use]
pub fn platform_of(limits: &Limits, host: &str) -> Option<String> {
    limits
        .oauth_platform_redirect_hosts
        .iter()
        .map(|p| p.trim().to_ascii_lowercase())
        .find(|p| !p.is_empty() && (host == p || host.ends_with(&format!(".{p}"))))
}

/// The one platform every one of a registration's redirect hosts belongs to; `None` when any host isn't a platform's,
/// or they name different platforms (a mixed list gets the ordinary limits).
#[must_use]
pub fn platform_of_all(limits: &Limits, hosts: &[String]) -> Option<String> {
    let mut found: Option<String> = None;
    for host in hosts {
        let platform = platform_of(limits, host)?;
        match &found {
            Some(p) if *p != platform => return None,
            _ => found = Some(platform),
        }
    }
    found
}

fn is_under(host: &str, domain: &str) -> bool {
    host == domain || host.ends_with(&format!(".{domain}"))
}

/// A platform's egress ranges: `VISUALCI_OAUTH_PLATFORM_ADDRESSES`'s for it when set, else Anthropic's constant for
/// claude.ai and claude.com, OpenAI's fetched list for chatgpt.com, and none for any other platform.
pub async fn ranges(limits: &Limits, platform: &str) -> Vec<String> {
    for entry in limits.oauth_platform_addresses.split(';') {
        if let Some((host, cidrs)) = entry.split_once('=')
            && host.trim().eq_ignore_ascii_case(platform)
        {
            return cidrs.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
        }
    }
    if is_under(platform, "claude.ai") || is_under(platform, "claude.com") {
        return ANTHROPIC_OUTBOUND.iter().map(|c| (*c).to_string()).collect();
    }
    if is_under(platform, "chatgpt.com") {
        return laravel::cache::get::<Vec<String>>(OPENAI_CACHE).await.ok().flatten().unwrap_or_default();
    }
    Vec::new()
}

/// Whether `ip` (as the trusted proxies resolve it) is in the platform's egress ranges.
pub async fn verified(limits: &Limits, platform: &str, ip: std::net::IpAddr) -> bool {
    ranges(limits, platform).await.iter().any(|r| crate::forge::webhook_senders::in_range(ip, r))
}

/// The broadest prefix taken from a fetched list: an IPv4 /16 or an IPv6 /32. A broader one (a /0 or a /8 from a
/// broken or tampered list) would give the platform allowance to much of the internet.
const BROADEST_IPV4: u8 = 16;
const BROADEST_IPV6: u8 = 32;

/// Whether `cidr` (`address/length`) parses and is no broader than [`BROADEST_IPV4`] or [`BROADEST_IPV6`].
fn narrow_enough(cidr: &str) -> bool {
    let Some((address, length)) = cidr.split_once('/') else { return false };
    let (Ok(address), Ok(length)) = (address.parse::<std::net::IpAddr>(), length.parse::<u8>()) else { return false };
    match address {
        std::net::IpAddr::V4(_) => (BROADEST_IPV4..=32).contains(&length),
        std::net::IpAddr::V6(_) => (BROADEST_IPV6..=128).contains(&length),
    }
}

/// The prefixes in OpenAI's list (`{"prefixes": [{"ipv4Prefix": …}, {"ipv6Prefix": …}]}`). An entry that doesn't
/// parse, or is broader than an IPv4 /16 or an IPv6 /32, is skipped with a warning.
#[must_use]
pub fn openai_prefixes(body: &Value) -> Vec<String> {
    body["prefixes"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|p| p["ipv4Prefix"].as_str().or_else(|| p["ipv6Prefix"].as_str()))
                .filter(|cidr| {
                    let ok = narrow_enough(cidr);
                    if !ok {
                        tracing::warn!(prefix = %cidr, "OpenAI's egress ranges: skipping a malformed or too-broad prefix");
                    }
                    ok
                })
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Read OpenAI's list into the cache store, keeping the last good copy (30 days) when a read fails. Returns how many
/// prefixes it holds.
///
/// # Errors
/// When the list can't be read or has no usable prefixes (every entry skipped counts as a failed read).
pub async fn refresh_openai() -> laravel::Result<usize> {
    use laravel::time::ToSpan;
    let response = laravel::http::client::get(OPENAI_CONNECTORS_URL).accept_json().await?;
    if !response.successful() {
        return Err(laravel::Error::msg(format!("{OPENAI_CONNECTORS_URL}: HTTP {}", response.status())));
    }
    let prefixes = openai_prefixes(&response.json()?);
    if prefixes.is_empty() {
        return Err(laravel::Error::msg(format!("{OPENAI_CONNECTORS_URL} lists no usable prefixes")));
    }
    let n = prefixes.len();
    laravel::cache::put(OPENAI_CACHE, prefixes, 30.days()).await?;
    laravel::cache::put(OPENAI_CACHE_AT, laravel::now().timestamp().as_second(), 30.days()).await?;
    Ok(n)
}

/// How long ago OpenAI's list was last read (`None` when never).
pub async fn openai_age_seconds() -> Option<i64> {
    let at: i64 = laravel::cache::get(OPENAI_CACHE_AT).await.ok().flatten()?;
    Some(laravel::now().timestamp().as_second() - at)
}

/// Hourly: read OpenAI's list when it's missing or a day old ([`refresh_openai`]). The heartbeat
/// (`VISUALCI_PLATFORM_ADDRESSES_HEARTBEAT_URL`) is healthy while the copy kept is under two days old, so a source that
/// keeps failing alerts before the last good copy runs out.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RefreshPlatformAddresses;

#[job]
impl RefreshPlatformAddresses {
    async fn handle(self) -> laravel::Result<()> {
        use crate::heartbeat::{Heartbeat, push};
        let age = openai_age_seconds().await;
        let mut error = None;
        if age.is_none_or(|a| a >= 86_400) {
            match refresh_openai().await {
                Ok(n) => tracing::info!(prefixes = n, "OpenAI's egress ranges read"),
                Err(e) => {
                    tracing::warn!(error = %e, "OpenAI's egress ranges couldn't be read: keeping the last good copy");
                    error = Some(e.to_string());
                }
            }
        }
        let health = match openai_age_seconds().await {
            Some(a) if a < 2 * 86_400 => Ok(()),
            _ => Err(error.unwrap_or_else(|| "OpenAI's egress ranges are over two days old".into())),
        };
        push(Heartbeat::PlatformAddresses, health).await;
        Ok(())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(RefreshPlatformAddresses).hourly().without_overlapping().blocking();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Anthropic publishes no machine-readable list: its ranges are a constant someone verifies against the docs.
    /// This fails 90 days after the last check: verify them at ANTHROPIC_RANGES_SOURCE, update the constant and the
    /// date.
    #[test]
    fn anthropics_ranges_were_verified_in_the_last_90_days() {
        let verified: laravel::time::Timestamp =
            format!("{ANTHROPIC_RANGES_VERIFIED}T00:00:00Z").parse().expect("a date");
        let age_days =
            (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("after 1970").as_secs() as i64
                - verified.as_second())
                / 86_400;
        assert!(
            age_days <= 90,
            "Anthropic's outbound ranges were last verified {age_days} days ago: check {ANTHROPIC_RANGES_SOURCE}, \
             update ANTHROPIC_OUTBOUND and ANTHROPIC_RANGES_VERIFIED"
        );
    }

    #[test]
    fn openais_list_is_read() {
        let body = serde_json::json!({ "creationTime": "x", "prefixes": [
            { "ipv4Prefix": "100.31.168.162/32" }, { "ipv6Prefix": "2001:db8::/32" }, { "other": 1 } ] });
        assert_eq!(openai_prefixes(&body), vec!["100.31.168.162/32".to_string(), "2001:db8::/32".to_string()]);
    }

    #[test]
    fn openais_list_skips_prefixes_that_are_too_broad() {
        let body = serde_json::json!({ "prefixes": [
            { "ipv4Prefix": "0.0.0.0/0" }, { "ipv4Prefix": "10.0.0.0/8" }, { "ipv4Prefix": "100.31.0.0/16" },
            { "ipv6Prefix": "::/0" }, { "ipv6Prefix": "2001::/16" }, { "ipv6Prefix": "2001:db8::/32" },
            { "ipv4Prefix": "not-a-prefix" } ] });
        assert_eq!(openai_prefixes(&body), vec!["100.31.0.0/16".to_string(), "2001:db8::/32".to_string()]);
        let only_broad =
            serde_json::json!({ "prefixes": [{ "ipv4Prefix": "0.0.0.0/0" }, { "ipv4Prefix": "10.0.0.0/8" }] });
        assert!(openai_prefixes(&only_broad).is_empty(), "nothing usable: refresh_openai treats it as a failed read");
    }
}
