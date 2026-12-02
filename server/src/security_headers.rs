//! Security headers on every response: `nosniff`, a referrer policy, no framing, and a Content-Security-Policy that
//! lets the app's pages run only VisualCI's own scripts (and Plausible's and Cloudflare's analytics), so script
//! injected into a page or served from the app's origin by mistake doesn't run. A route that sets its own policy (the
//! gallery's sandbox) keeps it.
//!
//! The app's `index.html` has two inline scripts (the theme, before the page draws; Plausible's queue in production).
//! Their SHA-256 hashes are read from the built page at startup, so the policy always matches the page it's served
//! with. There's no `form-action`: Chrome applies it to every redirect after a form posts, which would block an MCP
//! client's OAuth callback; the app's forms all submit through JavaScript.

use std::sync::OnceLock;

use axum::{
    extract::Request,
    http::{HeaderValue, header},
    middleware::Next,
    response::Response,
};
use base64::Engine;
use sha2::{Digest, Sha256};

/// The built page whose inline scripts the policy allows.
const INDEX: &str = "frontend/dist/index.html";

/// Plausible, DocSpring's self-hosted analytics (`frontend/analytics.ts`).
const ANALYTICS: &str = "https://pa.docspring.com";
/// Cloudflare's Web Analytics beacon, which Cloudflare adds to pages it serves, and where it reports.
const CLOUDFLARE_SCRIPT: &str = "https://static.cloudflareinsights.com";
const CLOUDFLARE_REPORT: &str = "https://cloudflareinsights.com";

static POLICY: OnceLock<HeaderValue> = OnceLock::new();

const CROSS_ORIGIN_RESOURCE_POLICY: header::HeaderName =
    header::HeaderName::from_static("cross-origin-resource-policy");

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
    let scripts = std::iter::once("'self'".to_string())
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
         font-src 'self' data:; connect-src 'self' {ANALYTICS} {CLOUDFLARE_REPORT}; frame-src 'self'; object-src 'none'; \
         base-uri 'self'; frame-ancestors 'none'"
    )
}

/// Build the policy once, from the built page (none there: no inline scripts allowed) and the storage origin.
pub fn init(storage_endpoint: Option<&str>) {
    let html = std::fs::read_to_string(INDEX).unwrap_or_default();
    let storage = storage_endpoint.and_then(|e| url::Url::parse(e).ok()).map(|u| u.origin().ascii_serialization());
    let value = policy(&inline_script_hashes(&html), storage.as_deref());
    let _ = POLICY.set(HeaderValue::from_str(&value).unwrap_or(HeaderValue::from_static("default-src 'self'")));
}

/// The middleware: adds the headers a response doesn't already have, and drops `x-powered-by`.
pub async fn add(request: Request, next: Next) -> Response {
    let gallery = request.uri().path().starts_with("/g/");
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    h.remove("x-powered-by");
    if gallery {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
        h.insert(CROSS_ORIGIN_RESOURCE_POLICY, HeaderValue::from_static("cross-origin"));
    }
    h.entry(header::X_CONTENT_TYPE_OPTIONS).or_insert(HeaderValue::from_static("nosniff"));
    h.entry(header::REFERRER_POLICY).or_insert(HeaderValue::from_static("strict-origin-when-cross-origin"));
    h.entry(header::X_FRAME_OPTIONS).or_insert(HeaderValue::from_static("DENY"));
    if let Some(policy) = POLICY.get() {
        h.entry(header::CONTENT_SECURITY_POLICY).or_insert(policy.clone());
    }
    response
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
                "script-src 'self' https://pa.docspring.com https://static.cloudflareinsights.com 'sha256-abc';"
            ),
            "{p}"
        );
        assert!(p.contains("img-src 'self' data: blob: https: http://docspring-dev.hs:5190;"), "{p}");
        assert!(p.contains("frame-ancestors 'none'"));
        assert!(!p.contains("unsafe-eval") && !p.contains("form-action"));
    }
}
