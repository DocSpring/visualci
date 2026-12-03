//! The React app (sc-8900): Laravel serves the built frontend's files from `public/` as they are, and any other page
//! path gets the app's `index.html`, so client-side routes such as `/docspring/billing` load. A path that names a file
//! (`/favicon.ico`, `/logo.png`) and isn't there gets a 404 instead of the page: crawlers would take the HTML for the
//! file, and Cloudflare caches by extension for hours. So does anything under `/api/`, and anything but GET or HEAD.

use axum::http::{Method, Uri};

use super::hosts::{Host, HostUrls};

/// Whether the path's last segment names a file (`logo.png`), other than an HTML page.
#[must_use]
pub fn names_a_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .and_then(|last| last.rsplit_once('.'))
        .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && !ext.eq_ignore_ascii_case("html"))
}

/// The web group's fallback. Only the app host serves the app's pages (or every host, when the hosts aren't
/// configured): another host's unknown paths, such as an MCP or API path that doesn't exist, are a 404, never the app.
pub async fn app_shell(
    method: Method,
    uri: Uri,
    headers: axum::http::HeaderMap,
    hosts: laravel::config::Section<HostUrls>,
    auth: laravel::auth::Auth<crate::models::User>,
) -> laravel::Result<laravel::http::Response> {
    let path = uri.path();
    if !(method == Method::GET || method == Method::HEAD) || names_a_file(path) || path.starts_with("/api/") {
        return Err(laravel::abort(404));
    }
    let configured = [&hosts.site, &hosts.app, &hosts.api, &hosts.mcp].iter().all(|u| u.is_some());
    let host = headers.get(axum::http::header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
    let host = host.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(h, _)| h);
    if configured && hosts.classify(&host.to_ascii_lowercase()) != Some(Host::App) {
        return Err(laravel::abort(404));
    }
    // `/` on the app is the list of your organizations. Signed out, it's the site: the landing page never shows on
    // the app. This reads the session, not whether its cookie is there: signing out leaves a new, signed-out session
    // (3 Dec 2026, "Sign out" landed on the landing page at app.visualci.com).
    if configured && path == "/" && auth.user().await?.is_none() {
        let site = laravel::http::Redirect::to(format!("{}/", hosts.site())).status(307);
        return Ok(laravel::http::Response::new(site).with_header("cache-control", "no-store"));
    }
    // The page the security policy was built from at boot; read now only when there was none then (a dev server)
    let html = match super::security::index_html() {
        Some(html) => html.to_string(),
        None => tokio::fs::read_to_string(laravel::config().app.public_path("index.html"))
            .await
            .map_err(|_| laravel::abort(404))?,
    };
    Ok(laravel::http::Response::new(laravel::view::Html::raw(html)).with_header("cache-control", "no-cache"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_paths_are_told_apart_from_pages() {
        for page in ["/", "/docspring/billing", "/account", "/docs.html", "/a.b/c"] {
            assert!(!names_a_file(page), "{page}");
        }
        for file in ["/favicon.ico", "/logo.png", "/assets/app-1234.js", "/robots.txt"] {
            assert!(names_a_file(file), "{file}");
        }
    }
}
