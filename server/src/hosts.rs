//! Routing by hostname. One server answers for four hosts (`settings.hosts`):
//!
//! - the site (`visualci.com`): the landing page, `/docs`, `llms.txt`, `install.sh` and the CLI downloads;
//! - the app (`app.visualci.com`): the React app, sign-in and the app's own `/api/ui` and `/api/auth` calls;
//! - the API (`api.visualci.com`): `/api/v1`, for the CLI and clients;
//! - the MCP server (`mcp.visualci.com`): `/mcp`.
//!
//! A request for a path that belongs to another host gets a 308 there, with its path and query. Clients drop the
//! `Authorization` header when a redirect changes host (curl, reqwest, fetch), so a redirect would break every CLI
//! and MCP config that still uses `https://visualci.com`: requests to `/api/v1` and `/mcp` on the site that carry a
//! token are served where they are instead.
//!
//! Requests for any other host (localhost, the cluster-internal `web.visualci.svc` the renderers use, a dev server)
//! are served as they come, and so is everything when `settings.hosts` isn't set.

use axum::{
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use axum_extra::extract::cookie::{Cookie, CookieJar};

use crate::{controllers::session::SESSION_COOKIE, settings::HostSettings};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Site,
    App,
    Api,
    Mcp,
}

/// The four hosts' base URLs (scheme and host, no trailing slash) and their host names.
#[derive(Clone, Debug)]
pub struct Hosts {
    urls: [(Host, String, String); 4],
}

impl Hosts {
    /// `None` when a URL doesn't parse or has no host.
    #[must_use]
    pub fn new(settings: &HostSettings) -> Option<Self> {
        let entry = |host: Host, url: &str| -> Option<(Host, String, String)> {
            let base = url.trim_end_matches('/').to_string();
            let name = url::Url::parse(&base).ok()?.host_str()?.to_ascii_lowercase();
            Some((host, base, name))
        };
        Some(Self {
            urls: [
                entry(Host::Site, &settings.site_url)?,
                entry(Host::App, &settings.app_url)?,
                entry(Host::Api, &settings.api_url)?,
                entry(Host::Mcp, &settings.mcp_url)?,
            ],
        })
    }

    fn classify(&self, name: &str) -> Option<Host> {
        self.urls.iter().find(|(_, _, n)| n == name).map(|(host, _, _)| *host)
    }

    fn url(&self, host: Host) -> &str {
        self.urls.iter().find(|(h, _, _)| *h == host).map_or("", |(_, url, _)| url.as_str())
    }

    /// The host names, for the MCP server's allowed hosts.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.urls.iter().map(|(_, _, name)| name.clone()).collect()
    }
}

/// Which host a path belongs to; `None` for paths every host serves.
fn home_of(path: &str) -> Option<Host> {
    let under = |prefix: &str| path == prefix || path.starts_with(&format!("{prefix}/"));
    if under("/mcp") {
        return Some(Host::Mcp);
    }
    if under("/api/v1") {
        return Some(Host::Api);
    }
    if path == "/" || under("/docs") || under("/cli") || matches!(path, "/llms.txt" | "/llms-full.txt" | "/install.sh")
    {
        return Some(Host::Site);
    }
    // Health checks, the renderers, Stripe's webhook (Stripe doesn't follow redirects), built assets and files.
    if matches!(path, "/_health" | "/_ping" | "/status")
        || under("/internal")
        || under("/webhooks")
        || under("/assets")
        || names_a_file(path)
    {
        return None;
    }
    // Sign-in, the app's API and every client-side route (`/account`, `/<org>/...`).
    Some(Host::App)
}

/// `/favicon.ico`, `/site.webmanifest`: a last segment with an extension.
fn names_a_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .and_then(|last| last.rsplit_once('.'))
        .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && ext != "html")
}

fn request_host(request: &Request) -> Option<String> {
    let raw = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| request.uri().authority().map(|a| a.as_str().to_string()))?;
    // Drop the port (and an IPv6 literal's brackets don't matter: those are never one of ours).
    let name = raw.rsplit_once(':').map_or(raw.as_str(), |(name, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) { name } else { raw.as_str() }
    });
    Some(name.to_ascii_lowercase())
}

fn has_token(headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("Bearer ") && v.len() > "Bearer ".len())
}

fn redirect(status: StatusCode, to: &str) -> Response {
    let mut response = status.into_response();
    if let Ok(value) = HeaderValue::from_str(to) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

pub async fn route_by_host(State(hosts): State<Option<Hosts>>, request: Request, next: Next) -> Response {
    let Some(hosts) = hosts else { return next.run(request).await };
    let Some(here) = request_host(&request).and_then(|name| hosts.classify(&name)) else {
        return next.run(request).await;
    };
    let path = request.uri().path().to_string();
    let path_and_query = request.uri().path_and_query().map_or(path.clone(), |pq| pq.as_str().to_string());
    let jar = CookieJar::from_headers(request.headers());
    let signed_in = jar.get(SESSION_COOKIE).is_some();

    // `/` on the app is the list of your organizations; signed out, it's the landing page on the site.
    if path == "/" && here == Host::App {
        if signed_in {
            return next.run(request).await;
        }
        return redirect(StatusCode::TEMPORARY_REDIRECT, &format!("{}/", hosts.url(Host::Site)));
    }
    // A session cookie on the site is from before the app had its own host: sign-in now happens on the app, so
    // clear it and send its owner there.
    if path == "/" && here == Host::Site && signed_in {
        // The removal only reaches the response for a cookie the request carried, so it starts from the request's.
        let jar = jar.remove(Cookie::build(SESSION_COOKIE).path("/").build());
        return (jar, redirect(StatusCode::TEMPORARY_REDIRECT, &format!("{}/", hosts.url(Host::App)))).into_response();
    }

    match home_of(&path) {
        None => next.run(request).await,
        Some(home) if home == here => next.run(request).await,
        // Existing CLIs and MCP configs point at the site; they lose their token on a cross-host redirect.
        Some(Host::Api | Host::Mcp) if here == Host::Site && has_token(request.headers()) => next.run(request).await,
        Some(home) => redirect(StatusCode::PERMANENT_REDIRECT, &format!("{}{path_and_query}", hosts.url(home))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_belong_to_their_hosts() {
        assert_eq!(home_of("/"), Some(Host::Site));
        assert_eq!(home_of("/docs"), Some(Host::Site));
        assert_eq!(home_of("/docs/agents/"), Some(Host::Site));
        assert_eq!(home_of("/docs/agents.md"), Some(Host::Site));
        assert_eq!(home_of("/llms.txt"), Some(Host::Site));
        assert_eq!(home_of("/install.sh"), Some(Host::Site));
        assert_eq!(home_of("/cli/visualci-x86_64-unknown-linux-gnu"), Some(Host::Site));
        assert_eq!(home_of("/mcp"), Some(Host::Mcp));
        assert_eq!(home_of("/mcpx"), Some(Host::App));
        assert_eq!(home_of("/api/v1/builds"), Some(Host::Api));
        assert_eq!(home_of("/api/ui/me"), Some(Host::App));
        assert_eq!(home_of("/auth/github/callback"), Some(Host::App));
        assert_eq!(home_of("/docspring/pdfs/builds/2"), Some(Host::App));
        assert_eq!(home_of("/favicon.ico"), None);
        assert_eq!(home_of("/assets/index-abc.js"), None);
        assert_eq!(home_of("/_health"), None);
        assert_eq!(home_of("/internal/renderer/claim"), None);
        assert_eq!(home_of("/webhooks/stripe"), None);
    }
}
