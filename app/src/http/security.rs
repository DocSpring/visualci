//! Security headers on every response (sc-8900, ported from today's server): `nosniff`, a referrer policy, no framing,
//! and a Content-Security-Policy that lets the app's pages run only VisualCI's own scripts (and Plausible's and
//! Cloudflare's analytics), so script injected into a page or served from the app's origin by mistake doesn't run. A
//! route that sets its own headers (the gallery's sandbox) keeps them, and the gallery's images may be embedded
//! anywhere (`/g/`: CORS and CORP cross-origin).
//!
//! The app's `index.html` has inline scripts (the theme, before the page draws; Plausible's queue in production).
//! Their SHA-256 hashes are read from the built page (`VISUALCI_FRONTEND_DIR`, default `frontend/dist`) the first
//! time a response goes out, so the policy always matches the page it's served with. There's no `form-action`:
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

static POLICY: OnceLock<HeaderValue> = OnceLock::new();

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

/// The built app and the storage's public endpoint, for the policy.
#[derive(Clone, laravel::config::Section)]
pub struct Frontend {
    #[env("VISUALCI_FRONTEND_DIR", default = "frontend/dist")]
    pub dir: String,
    #[env("S3_PUBLIC_ENDPOINT")]
    pub storage_endpoint: Option<String>,
}

/// An origin (`scheme://host[:port]`) from a URL.
fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let authority = rest.split('/').next().filter(|a| !a.is_empty())?;
    Some(format!("{}://{}", scheme.to_ascii_lowercase(), authority.to_ascii_lowercase()))
}

fn built_policy(frontend: &Frontend) -> HeaderValue {
    let html = std::fs::read_to_string(std::path::Path::new(&frontend.dir).join("index.html")).unwrap_or_default();
    let storage = frontend.storage_endpoint.as_deref().and_then(origin);
    HeaderValue::from_str(&policy(&inline_script_hashes(&html), storage.as_deref()))
        .unwrap_or(HeaderValue::from_static("default-src 'self'"))
}

/// Global middleware: adds the headers a response doesn't already have, and drops `x-powered-by`.
#[middleware]
pub async fn security_headers(frontend: laravel::config::Section<Frontend>, request: Request, next: Next) -> Response {
    let gallery = request.path().starts_with("/g/");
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
    let policy = POLICY.get_or_init(|| built_policy(&frontend));
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert(policy.clone());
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
        assert_eq!(origin("http://Docspring-Dev.hs:5190/bucket").as_deref(), Some("http://docspring-dev.hs:5190"));
    }
}
