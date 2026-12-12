//! Security headers on every response (sc-8900, ported from today's server): `nosniff`, a referrer policy, no framing,
//! and a Content-Security-Policy that lets the app's pages run only VisualCI's own scripts (and Plausible's and
//! Cloudflare's analytics), so script injected into a page or served from the app's origin by mistake doesn't run. A
//! route that sets its own headers (the gallery's sandbox) keeps them, and the gallery's images may be embedded
//! anywhere (`/g/`: CORS and CORP cross-origin). The app's HTML pages say `X-Robots-Tag: noindex`: search engines
//! index the site, never the app.
//!
//! The app's `index.html` has inline scripts (the theme, before the page draws; Plausible's queue in production).
//! Their SHA-256 hashes are read at boot from the built page the server serves, `public/index.html` under the
//! application's base path (the frontend in the same image), so the policy always matches the page it's served with.
//! In production a page with no inline scripts (or none at all) stops the boot ([`check`]): the theme script would be
//! blocked. There's no `form-action`:
//! Chrome applies it to every redirect after a form posts, which would block an MCP client's OAuth callback.

use std::sync::OnceLock;

use axum::http::{HeaderValue, header};
use base64::Engine;
use laravel::http::{Next, Request, Response, middleware};
use sha2::{Digest, Sha256};

/// Plausible, DocSpring's self-hosted analytics.
const ANALYTICS: &str = "https://pa.docspring.com";
/// Cloudflare's Web Analytics beacon, which Cloudflare adds to pages it serves, and where it reports.
const CLOUDFLARE_SCRIPT: &str = "https://static.cloudflareinsights.com";
const CLOUDFLARE_REPORT: &str = "https://cloudflareinsights.com";
/// Sentry's ingest for the app's browser errors (frontend/src/lib/errors.ts, the visualci-prod-js project).
const SENTRY_INGEST: &str = "https://o97821.ingest.us.sentry.io";

static POLICY: OnceLock<HeaderValue> = OnceLock::new();
/// The page the policy was built from, served as it was read (`app_shell`), so the hashes always match it.
static INDEX: OnceLock<String> = OnceLock::new();

/// The app's `index.html` as it was at boot, when there was one.
#[must_use]
pub fn index_html() -> Option<&'static str> {
    INDEX.get().map(String::as_str)
}

/// `'sha256-…'` for each inline `<script>` (one without `src`) in `html`.
#[must_use]
pub fn inline_script_hashes(html: &str) -> Vec<String> {
    let mut hashes = Vec::new();
    let mut rest = html;
    while let Some(open) = rest.find("<script") {
        let after = &rest[open..];
        let Some(gt) = after.find('>') else { break };
        let tag = &after[..gt];
        let body_start = gt + 1;
        let Some(close) = after[body_start..].find("</script>") else { break };
        if !tag.contains("src=") {
            let body = &after[body_start..body_start + close];
            let digest = Sha256::digest(body.as_bytes());
            hashes.push(format!("'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(digest)));
        }
        rest = &after[body_start + close + "</script>".len()..];
    }
    hashes
}

/// The policy for a page whose inline scripts hash to `hashes`, with images also from `storage` (the bucket's public
/// origin, for a development server; production's is HTTPS, which `https:` covers).
#[must_use]
pub fn policy(hashes: &[String], storage: Option<&str>) -> String {
    // 'wasm-unsafe-eval' lets a page compile WebAssembly (the Compare two PDFs tool's crates/visualci-wasm, which the
    // app serves with the rest of the site) and nothing else: eval and new Function stay blocked.
    let scripts = ["'self'", "'wasm-unsafe-eval'"]
        .into_iter()
        .map(str::to_string)
        .chain([ANALYTICS.to_string(), CLOUDFLARE_SCRIPT.to_string()])
        .chain(hashes.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ");
    let images = ["'self'", "data:", "blob:", "https:"]
        .into_iter()
        .map(str::to_string)
        .chain(storage.map(str::to_string))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "default-src 'self'; script-src {scripts}; style-src 'self' 'unsafe-inline'; img-src {images}; \
         font-src 'self' data:; connect-src 'self' {ANALYTICS} {CLOUDFLARE_REPORT} {SENTRY_INGEST}; frame-src 'self'; object-src 'none'; \
         base-uri 'self'; frame-ancestors 'none'"
    )
}

/// An origin (`scheme://host[:port]`) from a URL.
fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let authority = rest.split('/').next().filter(|a| !a.is_empty())?;
    Some(format!("{}://{}", scheme.to_ascii_lowercase(), authority.to_ascii_lowercase()))
}

/// The policy for the page at `page`, or a message when it's missing or has no inline scripts to allow.
///
/// # Errors
/// That message.
pub fn policy_for(page: &std::path::Path, storage: Option<&str>) -> Result<String, String> {
    let html = std::fs::read_to_string(page).unwrap_or_default();
    let hashes = inline_script_hashes(&html);
    if hashes.is_empty() {
        return Err(format!("{} has no inline scripts: the policy would block the theme script", page.display()));
    }
    Ok(policy(&hashes, storage))
}

/// Build the policy from the served page (`public/index.html` under the base path), once, at boot.
///
/// # Errors
/// In production, when the page is missing or has no inline scripts to allow; elsewhere that's only logged.
pub fn check(config: &laravel::config::Config, production: bool) -> laravel::Result<()> {
    // The storage's public endpoint, for the policy's images
    let storage = config.section::<crate::config::Storage>().public_endpoint.as_deref().and_then(origin);
    let page = config.app.public_path("index.html");
    if let Ok(html) = std::fs::read_to_string(&page) {
        let _ = INDEX.set(html);
    }
    let value = match policy_for(&page, storage.as_deref()) {
        Ok(p) => p,
        Err(message) if production => return Err(laravel::Error::msg(message)),
        Err(message) => {
            tracing::warn!("{message}");
            policy(&[], storage.as_deref())
        }
    };
    let _ = POLICY.set(HeaderValue::from_str(&value).unwrap_or(HeaderValue::from_static("default-src 'self'")));
    Ok(())
}

/// Global middleware: adds the headers a response doesn't already have, drops `x-powered-by`, and gzips what
/// `compress` takes.
#[middleware]
pub async fn security_headers(request: Request, next: Next) -> Response {
    let gallery = request.path().starts_with("/g/");
    let assets = request.path().starts_with("/assets/");
    // The service worker: checked on every navigation, so a fix or its kill switch reaches browsers at once
    let worker = request.path() == "/sw.js";
    let gzip = super::compress::wanted(&request);
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    h.remove("x-powered-by");
    if gallery {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
        h.insert("cross-origin-resource-policy", HeaderValue::from_static("cross-origin"));
    }
    h.entry(header::X_CONTENT_TYPE_OPTIONS).or_insert(HeaderValue::from_static("nosniff"));
    h.entry(header::REFERRER_POLICY).or_insert(HeaderValue::from_static("strict-origin-when-cross-origin"));
    // Laravel's own default is SAMEORIGIN; VisualCI's pages are never framed (the policy's `frame-ancestors 'none'`)
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    // A page is always checked again (a stale one after a deploy would load assets that are gone); the built assets,
    // named by their content's hash, never change
    let ok = response.status().is_success();
    let h = response.headers_mut();
    let html = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/html"));
    if assets && !ok {
        // A miss during a rollout must not outlive it: Cloudflare caches a 404 on a .js or .css for minutes when the
        // origin doesn't say otherwise
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    } else if worker {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    } else if html {
        h.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-cache"));
        // The app's pages stay out of search: they're the same page shell until its script runs, so Google files
        // every build and snapshot page as a duplicate (and a gone one as a soft 404). The site (visualci.com) is
        // served elsewhere, and JSON, images and the gallery's files are left alone
        h.entry("x-robots-tag").or_insert(HeaderValue::from_static("noindex"));
    } else if assets {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
    }
    let h = response.headers_mut();
    let policy = POLICY.get().cloned().unwrap_or(HeaderValue::from_static("default-src 'self'"));
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert(policy);
    // Last: JSON, scripts and styles leave the app gzipped (sc-11292)
    super::compress::gzip(gzip, response).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_only_inline_scripts() {
        let html = r#"<head><script>var a = 1</script><script async src="https://pa.docspring.com/js/x.js"></script>
            <script type="module" src="/assets/app.js"></script><script>
  plausible.init()
</script></head>"#;
        let hashes = inline_script_hashes(html);
        assert_eq!(hashes.len(), 2);
        let expected = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(b"var a = 1"));
        assert_eq!(hashes[0], format!("'sha256-{expected}'"));
    }

    #[test]
    fn the_policy_allows_the_app_and_nothing_else() {
        let p = policy(&["'sha256-abc'".into()], Some("http://docspring-dev.hs:5190"));
        assert!(
            p.contains(
                "script-src 'self' 'wasm-unsafe-eval' https://pa.docspring.com https://static.cloudflareinsights.com 'sha256-abc';"
            ),
            "{p}"
        );
        assert!(p.contains("img-src 'self' data: blob: https: http://docspring-dev.hs:5190;"), "{p}");
        assert!(
            p.contains(
                "connect-src 'self' https://pa.docspring.com https://cloudflareinsights.com https://o97821.ingest.us.sentry.io;"
            ),
            "{p}"
        );
        assert!(p.contains("frame-ancestors 'none'"));
        assert!(!p.contains("'unsafe-eval'") && !p.contains("form-action"));
        assert_eq!(origin("http://Docspring-Dev.hs:5190/bucket").as_deref(), Some("http://docspring-dev.hs:5190"));
    }

    #[test]
    fn the_policy_lets_the_compare_pdfs_tool_run_its_wasm_but_not_eval() {
        let p = policy(&["'sha256-abc'".into()], None);
        let scripts = p.split("; ").find(|d| d.starts_with("script-src ")).expect("a script-src");
        assert!(scripts.split(' ').any(|s| s == "'wasm-unsafe-eval'"), "{p}");
        assert!(!scripts.split(' ').any(|s| s == "'unsafe-eval'"), "{p}");
    }

    #[test]
    fn a_page_without_inline_scripts_has_no_policy() {
        assert!(policy_for(std::path::Path::new("/nonexistent/index.html"), None).is_err());
        let dir = std::env::temp_dir().join(format!("visualci-csp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let page = dir.join("index.html");
        std::fs::write(&page, "<html><script src=\"/assets/app.js\"></script></html>").unwrap();
        assert!(policy_for(&page, None).is_err(), "only external scripts");
        std::fs::write(&page, "<html><script>theme()</script></html>").unwrap();
        assert!(policy_for(&page, None).unwrap().contains("'sha256-"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
