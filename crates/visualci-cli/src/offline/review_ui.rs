//! `visualci review`'s screens: the frontend's local build (local.html and its assets), embedded by build.rs. Any GET
//! that isn't the API or an asset is the page itself. The page and its assets are open (review_guard.rs) and hold no
//! data: the page reads the link's token from its address and asks `/api/local/info` for the rest.

use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};

include!(concat!(env!("OUT_DIR"), "/ui.rs"));

/// What the page may load: only its own files and its own inline scripts (by hash, from build.rs), so nothing it shows
/// (a snapshot's name, text) can bring code in.
fn csp() -> String {
    format!(
        "default-src 'self'; script-src 'self' {SCRIPT_HASHES}; style-src 'self' 'unsafe-inline'; img-src 'self' data: \
         blob:; font-src 'self'; connect-src 'self'; worker-src 'self' blob:; object-src 'none'; base-uri 'none'; \
         form-action 'none'; frame-ancestors 'none'"
    )
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, e)| e) {
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("png") => "image/png",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

/// GET of anything the routes don't name: an embedded asset, or the page.
pub async fn page(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    if let Some((name, bytes)) = FILES.iter().find(|(name, _)| *name == path && *name != "local.html") {
        return ([(header::CONTENT_TYPE, content_type(name))], *bytes).into_response();
    }
    let Some((_, html)) = FILES.iter().find(|(name, _)| *name == "local.html") else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "This visualci was built without its review screens. Install a released CLI \
             (https://visualci.com/docs/reference/cli/), or run `pnpm build:local` in frontend/ and build it again.",
        )
            .into_response();
    };
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()), (header::CONTENT_SECURITY_POLICY, csp())], *html)
        .into_response()
}

/// Whether this CLI has its screens.
#[must_use]
pub fn embedded() -> bool {
    FILES.iter().any(|(name, _)| *name == "local.html")
}
