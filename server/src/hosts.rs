//! Routing by hostname. One server answers for four hosts (`settings.hosts`), and each serves only its own paths:
//!
//! - the site (`visualci.com`): a static site. The prerendered landing page, `/docs` (HTML and Markdown), `llms.txt`,
//!   `llms-full.txt`, `install.sh`, built assets and other files. No sessions, no app
//!   routes, no API.
//! - the app (`app.visualci.com`): the React app, sign-in and the app's own `/api/ui` and `/api/auth` calls.
//! - the API (`api.visualci.com`): `/api/v1` for the CLI and clients, Stripe's webhook and `/status`.
//! - the MCP server (`mcp.visualci.com`): `/mcp`.
//!
//! Anything else is a 404. The one redirect is the app's `/` for a visitor without a session, which goes to the landing
//! page. `/_health` and `/_ping` answer on the app, API and MCP hosts.
//!
//! Requests for any other host (the pods' own address for probes, the cluster-internal `web.visualci.svc` the renderers
//! use, a dev server, a self-hosted install) get every path, and so does everything when `settings.hosts` isn't set.

use axum::{
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::Next,
    response::{Html, IntoResponse, Response},
};
use axum_extra::extract::cookie::CookieJar;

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

fn under(path: &str, prefix: &str) -> bool {
    path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

/// `/favicon.ico`, `/site.webmanifest`: a last segment with an extension.
fn names_a_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .and_then(|last| last.rsplit_once('.'))
        .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && ext != "html")
}

fn is_site_path(path: &str) -> bool {
    path == "/" || under(path, "/docs") || matches!(path, "/llms.txt" | "/llms-full.txt" | "/install.sh")
}

/// Whether `host` serves `path`.
fn serves(host: Host, path: &str) -> bool {
    let health = matches!(path, "/_health" | "/_ping");
    match host {
        Host::Site => is_site_path(path) || under(path, "/assets") || names_a_file(path),
        Host::Api => health || under(path, "/api/v1") || under(path, "/webhooks") || path == "/status",
        Host::Mcp => health || under(path, "/mcp"),
        // The app's client-side routes (`/account`, `/<org>/...`) can be any path, so the app serves everything that
        // isn't another host's.
        Host::App => {
            path == "/"
                || !(is_site_path(path)
                    || under(path, "/api/v1")
                    || under(path, "/webhooks")
                    || under(path, "/internal")
                    || under(path, "/mcp")
                    || path == "/status")
        }
    }
}

fn request_host(request: &Request) -> Option<String> {
    let raw = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| request.uri().authority().map(|a| a.as_str().to_string()))?;
    let name = match raw.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
        _ => raw.as_str(),
    };
    Some(name.to_ascii_lowercase())
}

fn not_found(site_url: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CACHE_CONTROL, "no-store")],
        Html(format!(
            "<!doctype html><meta charset=\"utf-8\"><title>Not found · VisualCI</title>\
             <p>There's nothing here. See <a href=\"{site_url}/\">VisualCI</a> or <a href=\"{site_url}/docs/\">the \
             docs</a>.</p>\n"
        )),
    )
        .into_response()
}

pub async fn route_by_host(State(hosts): State<Option<Hosts>>, mut request: Request, next: Next) -> Response {
    let Some(hosts) = hosts else { return next.run(request).await };
    let Some(here) = request_host(&request).and_then(|name| hosts.classify(&name)) else {
        return next.run(request).await;
    };
    let path = request.uri().path().to_string();

    // `/` on the app is the list of your organizations; without a session, the landing page.
    if here == Host::App && path == "/" && CookieJar::from_headers(request.headers()).get(SESSION_COOKIE).is_none() {
        let mut response = StatusCode::TEMPORARY_REDIRECT.into_response();
        if let Ok(to) = HeaderValue::from_str(&format!("{}/", hosts.url(Host::Site))) {
            response.headers_mut().insert(header::LOCATION, to);
        }
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return response;
    }
    if !serves(here, &path) {
        return not_found(hosts.url(Host::Site));
    }
    // The landing handler serves the static landing page on the site and the app on the app.
    request.extensions_mut().insert(here);
    let mut response = next.run(request).await;
    // The site is static: nothing it serves sets a cookie, and this makes sure of it.
    if here == Host::Site {
        response.headers_mut().remove(header::SET_COOKIE);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_host_serves_only_its_own_paths() {
        for path in ["/", "/docs/", "/docs/agents.md", "/llms.txt", "/install.sh", "/favicon.ico"] {
            assert!(serves(Host::Site, path), "site {path}");
        }
        for path in ["/account", "/docspring/pdfs", "/auth/github", "/api/ui/me", "/api/v1/builds", "/mcp", "/status"] {
            assert!(!serves(Host::Site, path), "site {path}");
        }
        assert!(!serves(Host::Site, "/_health"));
        for path in ["/", "/account", "/docspring/pdfs/builds/2", "/auth/github/callback", "/api/ui/me", "/assets/x.js"]
        {
            assert!(serves(Host::App, path), "app {path}");
        }
        for path in ["/docs/", "/llms.txt", "/install.sh", "/api/v1/builds", "/mcp", "/webhooks/stripe"] {
            assert!(!serves(Host::App, path), "app {path}");
        }
        assert!(serves(Host::App, "/mcpx"));
        for path in ["/api/v1/builds/x", "/webhooks/stripe", "/status", "/_health"] {
            assert!(serves(Host::Api, path), "api {path}");
        }
        for path in ["/", "/mcp", "/api/ui/me", "/favicon.ico", "/internal/renderer/claim"] {
            assert!(!serves(Host::Api, path), "api {path}");
        }
        assert!(serves(Host::Mcp, "/mcp"));
        assert!(serves(Host::Mcp, "/_health"));
        assert!(!serves(Host::Mcp, "/"));
        assert!(!serves(Host::Mcp, "/api/v1/builds"));
    }
}
