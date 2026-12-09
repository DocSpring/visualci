//! The React app (sc-8900): Laravel serves the built frontend's files from `public/` as they are, and any other page
//! path gets the app's `index.html`, so client-side routes such as `/docspring/billing` load. A path that names a file
//! (`/favicon.ico`, `/logo.png`) and isn't there gets a 404 instead of the page: crawlers would take the HTML for the
//! file, and Cloudflare caches by extension for hours. So does anything under `/api/`, and anything but GET or HEAD.
//! An asset this pod doesn't have (`/assets/…`, another build's during a rollout) comes from the store.

use axum::http::{Method, Uri};

use super::hosts::Host;
use crate::config::HostUrls;

/// Marks the app's shell, which the service worker answers from its copy for paths that had it (sc-11292).
pub const SHELL_HEADER: &str = "x-visualci-shell";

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
    let reads = method == Method::GET || method == Method::HEAD;
    // Another build's asset, during a rollout: the store has it (`super::assets`)
    if reads && let Some(name) = path.strip_prefix("/assets/") {
        return super::assets::from_store(name).await;
    }
    if !reads || names_a_file(path) || path.starts_with("/api/") {
        return Err(laravel::abort(404));
    }
    let configured = [&hosts.site, &hosts.app, &hosts.api, &hosts.mcp].iter().all(|u| u.is_some());
    let host = headers.get(axum::http::header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
    let host = host.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(h, _)| h);
    if configured && hosts.classify(&host.to_ascii_lowercase()) != Some(Host::App) {
        return Err(laravel::abort(404));
    }
    // `/` on the app is the list of your organizations. Signed out, it's the sign-in page, which comes back here: the
    // app never sends anyone to the site (a stranger run on 10 Dec 2026 opened app.visualci.com to sign in and landed
    // on the landing page). Other pages sign in where they are (`AppGate`); signing out goes to the site itself. This
    // reads the session, not whether its cookie is there: signing out leaves a new, signed-out session.
    if configured && path == "/" && auth.user().await?.is_none() {
        let sign_in = laravel::http::Redirect::to("/login").status(307);
        return Ok(laravel::http::Response::new(sign_in).with_header("cache-control", "no-store"));
    }
    // An organization's page under a slug it had before a rename: the same page under its slug now, for its members
    // and for an organization with a public project (others get the page as before, which says it isn't there, so a
    // private organization's new slug doesn't leak). Temporary and never cached: a rename back must not loop.
    if let Some(first) = path.trim_start_matches('/').split('/').next().filter(|s| !s.is_empty())
        && let Some(slug) = crate::models::Organization::renamed_from(first).await?
        && may_follow(&slug, auth.user().await?.as_ref()).await?
    {
        let rest = &path.trim_start_matches('/')[first.len()..];
        let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
        let to = laravel::http::Redirect::to(format!("/{slug}{rest}{query}")).status(302);
        return Ok(laravel::http::Response::new(to).with_header("cache-control", "no-store"));
    }
    // The page the security policy was built from at boot; read now only when there was none then (a dev server)
    let html = match super::security::index_html() {
        Some(html) => html.to_string(),
        None => tokio::fs::read_to_string(laravel::config().app.public_path("index.html"))
            .await
            .map_err(|_| laravel::abort(404))?,
    };
    let html = if configured { with_hosts(&html, &hosts) } else { html };
    // The service worker keeps a copy of this page for the paths it marks (frontend/public/sw.js)
    Ok(laravel::http::Response::new(laravel::view::Html::raw(html))
        .with_header("cache-control", "no-cache")
        .with_header(SHELL_HEADER, "1"))
}

/// Whether a visitor may be sent to a renamed organization's new slug: a member, or anyone when it has a public
/// project.
async fn may_follow(slug: &str, user: Option<&crate::models::User>) -> laravel::Result<bool> {
    let user_id = user.map(|u| u.id);
    let found: Option<i64> = laravel::db::query!(
        "SELECT 1::BIGINT FROM organizations o WHERE o.slug = {slug} AND ( \
           EXISTS (SELECT 1 FROM memberships m WHERE m.organization_id = o.id AND m.user_id = {user_id}) \
           OR EXISTS (SELECT 1 FROM projects p WHERE p.organization_id = o.id AND p.public AND p.deleted_at IS NULL))"
    )
    .scalar()
    .await?;
    Ok(found.is_some())
}

/// The page with the four hosts as meta tags after its `<meta charset>`, which the frontend reads
/// (frontend/src/lib/hosts.ts; the site's prerendered pages get the same tags from scripts/hosts.mjs). Meta
/// tags change none of the script hashes the security policy was built from.
#[must_use]
pub fn with_hosts(html: &str, hosts: &HostUrls) -> String {
    let attribute = |v: &str| v.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;");
    let tags: String = [("site", &hosts.site), ("app", &hosts.app), ("api", &hosts.api), ("mcp", &hosts.mcp)]
        .into_iter()
        .map(|(name, url)| {
            let url = url.as_deref().unwrap_or_default().trim().trim_end_matches('/');
            format!("<meta name=\"visualci-{name}-url\" content=\"{}\" />", attribute(url))
        })
        .collect();
    let lower = html.to_ascii_lowercase();
    match lower.find("<meta charset").and_then(|at| html[at..].find('>').map(|end| at + end + 1)) {
        Some(after) => format!("{}{tags}{}", &html[..after], &html[after..]),
        None => html.replacen("<head>", &format!("<head>{tags}"), 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_carries_the_hosts_after_its_charset() {
        let hosts = HostUrls {
            site: Some("https://visualci.test".into()),
            app: Some("https://app.visualci.test/".into()),
            api: Some("https://api.visualci.test".into()),
            mcp: Some("https://mcp.visualci.test\"><script>".into()),
        };
        let page = with_hosts("<!doctype html><html><head><meta charset=\"UTF-8\" /><title>x</title>", &hosts);
        assert!(page.starts_with(
            "<!doctype html><html><head><meta charset=\"UTF-8\" /><meta name=\"visualci-site-url\" \
             content=\"https://visualci.test\" /><meta name=\"visualci-app-url\" content=\"https://app.visualci.test\" />"
        ));
        assert!(page.contains("content=\"https://mcp.visualci.test&quot;&gt;&lt;script&gt;\""), "{page}");
        assert!(page.ends_with("<title>x</title>"));
    }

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
