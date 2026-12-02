//! Requests to servers an organization chose (a self-managed GitLab instance's base URL), ported from today's server:
//! only public addresses, no redirects, time limits and a size limit. Any organization's admin can add an instance, so
//! without these it could point VisualCI's servers at the cluster's own services or a cloud metadata address, or hang
//! or flood them.
//!
//! The address check is in DNS resolution, at connection time, so a name can't pass a check and then resolve
//! elsewhere. A base URL that is an IP literal skips the resolver, so callers refuse IP literals before sending.
//! `VISUALCI_FORGE_PRIVATE_ADDRESSES=1` allows private addresses, for a development server talking to a local GitLab.
//!
//! The GitLab of `VISUALCI_GITLAB_URL` and GitHub are this server's own choice, not an organization's: their requests
//! go out as they are.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use laravel::http::client::{self, PendingRequest, reqwest};
use laravel::prelude::*;
use laravel::stream::StreamExt;

/// The largest response body read from an organization's server.
pub const MAX_BODY: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, laravel::config::Section)]
pub struct Outbound {
    /// `1` lets requests reach private addresses: a development server's local GitLab only.
    #[env("VISUALCI_FORGE_PRIVATE_ADDRESSES")]
    pub private_addresses: Option<String>,
}

/// Whether requests may reach private addresses (`VISUALCI_FORGE_PRIVATE_ADDRESSES=1`, development only).
#[must_use]
pub fn private_allowed() -> bool {
    laravel::config().get::<Outbound>().is_some_and(|o| o.private_addresses.as_deref() == Some("1"))
}

/// Whether an address is on the public internet: not private, loopback, link-local (169.254.0.0/16: cloud metadata),
/// shared (100.64.0.0/10), multicast, documentation, reserved or unspecified, in IPv4 or IPv6.
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let s = v6.segments();
            // IPv4-compatible (::a.b.c.d) and 6to4 (2002::/16) addresses carry an IPv4 address to check
            if s[..6] == [0; 6] && !v6.is_loopback() && !v6.is_unspecified() {
                let o = v6.octets();
                return is_public(IpAddr::V4(std::net::Ipv4Addr::new(o[12], o[13], o[14], o[15])));
            }
            if s[0] == 0x2002 {
                let [a, b] = s[1].to_be_bytes();
                let [c, d] = s[2].to_be_bytes();
                return is_public(IpAddr::V4(std::net::Ipv4Addr::new(a, b, c, d)));
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                || (s[0] == 0x64 && s[1] == 0xff9b))
        }
    }
}

/// A resolver that keeps only public addresses.
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.filter(|a| is_public(a.ip())).collect();
            if addrs.is_empty() {
                return Err(format!("{host} has no public address").into());
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Whether a base URL is one this server chose (its GitLab, GitHub), not an organization.
fn trusted(base: &str) -> bool {
    let base = base.trim_end_matches('/');
    let gitlab =
        laravel::config().get::<super::gitlab::GitlabConfig>().map(|g| g.url.trim_end_matches('/').to_string());
    base.eq_ignore_ascii_case("https://api.github.com")
        || base.eq_ignore_ascii_case("https://github.com")
        || gitlab.is_some_and(|g| base.eq_ignore_ascii_case(&g))
}

/// How long a whole request to an organization's server may take, body included.
const DEADLINE: Duration = Duration::from_secs(30);

/// A request to an organization's server, guarded: public addresses only (unless allowed for development), no
/// proxy (a proxy would resolve the name itself, past the check), no redirects, a 10-second connection limit.
pub fn guard(request: PendingRequest) -> PendingRequest {
    let private = private_allowed();
    request.total_timeout(30.seconds()).configure_transport(move |builder| {
        let builder =
            builder.no_proxy().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(10));
        if private { builder } else { builder.dns_resolver(Arc::new(PublicOnly)) }
    })
}

/// A forge's answer: its status, headers and body.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub headers: reqwest::header::HeaderMap,
    pub body: String,
}

impl Reply {
    /// A header's value, when it's text.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    #[must_use]
    pub fn successful(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Send a request to `base` (a forge's base URL) and read its answer: guarded, and read up to [`MAX_BODY`], unless
/// `base` is a forge this server chose.
///
/// # Errors
/// When it can't connect (an address that isn't public among them), or the body is larger.
pub async fn exchange(request: PendingRequest, base: &str) -> laravel::Result<Reply> {
    if trusted(base) {
        let response = request.await?;
        return Ok(Reply {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.text().into_owned(),
        });
    }
    // One deadline for the whole exchange: a server dribbling its body a byte at a time can't hold a sign-in or the
    // hourly sync
    let read = async {
        let response = guard(request).stream().await?;
        let (status, headers) = (response.status().as_u16(), response.headers().clone());
        let mut body = Vec::new();
        let mut chunks = response.chunks();
        while let Some(chunk) = chunks.next().await {
            let chunk = chunk?;
            if body.len() + chunk.len() > MAX_BODY {
                return Err(laravel::Error::msg(format!("{base}'s response is larger than {MAX_BODY} bytes")));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Reply { status, headers, body: String::from_utf8_lossy(&body).into_owned() })
    };
    tokio::time::timeout(DEADLINE, read)
        .await
        .map_err(|_| laravel::Error::msg(format!("{base} took more than {} seconds to answer", DEADLINE.as_secs())))?
}

/// [`exchange`], for its status and body.
///
/// # Errors
/// As [`exchange`].
pub async fn send(request: PendingRequest, base: &str) -> laravel::Result<(u16, String)> {
    exchange(request, base).await.map(|r| (r.status, r.body))
}

/// [`send`], with the body as JSON (`null` for an error status whose body isn't JSON).
///
/// # Errors
/// As [`send`], or when a successful response's body isn't JSON.
pub async fn send_json(request: PendingRequest, base: &str) -> laravel::Result<(u16, serde_json::Value)> {
    let (status, body) = send(request, base).await?;
    match serde_json::from_str(&body) {
        Ok(json) => Ok((status, json)),
        Err(_) if !(200..300).contains(&status) => Ok((status, serde_json::Value::Null)),
        Err(e) => Err(laravel::Error::msg(format!("{base}: not JSON: {e}"))),
    }
}

/// A GET to `{base}{path}` with a token, as JSON.
///
/// # Errors
/// As [`send_json`].
pub async fn get_json(base: &str, token: &str, path: &str) -> laravel::Result<(u16, serde_json::Value)> {
    let base = base.trim_end_matches('/');
    send_json(client::get(format!("{base}{path}")).token(token).accept_json(), base).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_count() {
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "::10.0.0.1",
            "::169.254.169.254",
            "2002:a00:1::",
            "2002:a9fe:a9fe::",
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
        for public in ["1.1.1.1", "140.82.112.3", "2606:4700::1111", "2002:101:101::"] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
    }
}
