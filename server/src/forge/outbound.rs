//! Requests to servers an organization chose (a self-managed GitLab instance's base URL): only public addresses, no
//! redirects, time limits and a size limit. Any organization's admin can add an instance, so without these it could
//! point VisualCI's servers at the cluster's own services or a cloud metadata address, or hang or flood them.
//!
//! The address check is in DNS resolution, at connection time, so a name can't pass a check and then resolve
//! elsewhere. IP literals never reach the resolver: [`crate::models::gitlab_instances::normalise_base`] refuses them.
//! `VISUALCI_FORGE_PRIVATE_ADDRESSES=1` allows private addresses, for a development server talking to a local GitLab.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use loco_rs::prelude::*;

/// The largest response body read from a forge.
pub const MAX_BODY: usize = 8 * 1024 * 1024;

/// Whether private addresses are allowed (development only).
fn private_allowed() -> bool {
    std::env::var("VISUALCI_FORGE_PRIVATE_ADDRESSES").is_ok_and(|v| v == "1")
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

/// The client for a forge's API: public addresses only (unless allowed for development), no redirects, a 10-second
/// connection and 30-second request limit.
#[must_use]
pub fn client(user_agent: &str) -> reqwest::Client {
    let builder = reqwest::Client::builder()
        .user_agent(user_agent)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30));
    let builder = if private_allowed() { builder } else { builder.dns_resolver(Arc::new(PublicOnly)) };
    builder.build().unwrap_or_default()
}

/// A response's body as JSON, read up to [`MAX_BODY`].
///
/// # Errors
/// When the body is larger, can't be read, or isn't JSON.
pub async fn json<T: serde::de::DeserializeOwned>(mut response: reqwest::Response) -> Result<T> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| Error::string(&e.to_string()))? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(Error::string(&format!("the response is larger than {MAX_BODY} bytes")));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|e| Error::string(&e.to_string()))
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
        ] {
            assert!(!is_public(private.parse().unwrap()), "{private}");
        }
        for public in ["1.1.1.1", "140.82.112.3", "2606:4700::1111"] {
            assert!(is_public(public.parse().unwrap()), "{public}");
        }
    }

    #[tokio::test]
    async fn a_name_that_resolves_privately_is_never_connected_to() {
        let e = client("test").get("http://localhost:9/").send().await.unwrap_err();
        assert!(format!("{e:?}").contains("no public address"), "{e:?}");
    }
}
