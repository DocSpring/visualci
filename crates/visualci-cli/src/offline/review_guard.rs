//! Who may use `visualci review`'s server. It listens on 127.0.0.1 only, but any web page open in the person's browser
//! can still send requests to 127.0.0.1, a DNS-rebinding site can make its own name resolve there, and another user
//! of the machine can connect to it. So:
//!
//! - every request must name this server in its `Host` header (`127.0.0.1:<port>` or `localhost:<port>`), which a
//!   rebinding site can't: its requests carry its own name;
//! - the page and its scripts and styles (anything outside `/api/`) are open: they hold no data;
//! - every `/api/` request carries `Authorization: Bearer <token>`, the 256-bit random token in the link the CLI
//!   printed (`/#t=<token>`), compared in constant time. The token travels in the address's fragment, which a browser
//!   never sends to a server, and the page keeps it in its own origin's storage, which (unlike a cookie) is separate
//!   for each port: nothing usable reaches another server on 127.0.0.1, and two reviews on two ports never clash;
//! - an image is loaded by an `<img>`, which can't send that header, so its address carries a signature instead
//!   (`?s=`, a SHA-256 of the token and the image's path), which only an answer to an authorized request gives out;
//! - a change (anything but GET and HEAD) also needs an `Origin`, when present, that is this server.
//!
//! No cookies are set, and the server sends no CORS headers, so a browser never lets another origin read an answer,
//! nor send the `Authorization` header it would need.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

/// Where images are served: each address carries its signature ([`Guard::sign`]).
pub const IMAGES: &str = "/api/local/images/";

#[derive(Clone)]
pub struct Guard {
    pub port: u16,
    pub token: String,
}

/// 32 random bytes as hex.
///
/// # Errors
/// When the operating system has no randomness to give.
pub fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness for the review link: {e}"))?;
    Ok(hex::encode(bytes))
}

/// Equal strings, in time that doesn't depend on where they differ.
#[must_use]
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// An image path's signature under `token`: what `?s=` must be.
#[must_use]
pub fn sign(token: &str, path: &str) -> String {
    visualci_core::sha256_hex(format!("{token}\0image\0{path}").as_bytes())[..32].to_string()
}

/// An image's address, signed.
#[must_use]
pub fn signed(token: &str, path: &str) -> String {
    format!("{path}?s={}", sign(token, path))
}

fn query<'a>(request: &'a Request, key: &str) -> Option<&'a str> {
    request.uri().query()?.split('&').filter_map(|pair| pair.split_once('=')).find_map(|(k, v)| (k == key).then_some(v))
}

impl Guard {
    /// The hosts this server answers to.
    fn host_ok(&self, headers: &HeaderMap) -> bool {
        let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else { return false };
        host == format!("127.0.0.1:{}", self.port) || host == format!("localhost:{}", self.port)
    }

    fn origin_ok(&self, headers: &HeaderMap) -> bool {
        match headers.get(header::ORIGIN).and_then(|h| h.to_str().ok()) {
            None => true,
            Some(origin) => {
                origin == format!("http://127.0.0.1:{}", self.port)
                    || origin == format!("http://localhost:{}", self.port)
            }
        }
    }

    fn bearer_ok(&self, headers: &HeaderMap) -> bool {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer "))
            .is_some_and(|t| same(t, &self.token))
    }

    fn image_ok(&self, request: &Request) -> bool {
        let path = request.uri().path();
        request.method() == Method::GET
            && path.starts_with(IMAGES)
            && query(request, "s").is_some_and(|s| same(s, &sign(&self.token, path)))
    }

    /// What to answer instead of running the request, or `None` to run it.
    pub fn refuse(&self, request: &Request) -> Option<Response> {
        let headers = request.headers();
        if !self.host_ok(headers) {
            return Some(plain(StatusCode::MISDIRECTED_REQUEST, "This server answers only at 127.0.0.1 or localhost."));
        }
        if !request.uri().path().starts_with("/api/") {
            return None;
        }
        if !self.bearer_ok(headers) && !self.image_ok(request) {
            return Some(plain(
                StatusCode::UNAUTHORIZED,
                "Open the link `visualci review` printed: this server answers only to it.",
            ));
        }
        if !matches!(*request.method(), Method::GET | Method::HEAD) && !self.origin_ok(headers) {
            return Some(plain(StatusCode::FORBIDDEN, "Refused: this request didn't come from the review page."));
        }
        None
    }
}

fn plain(status: StatusCode, text: &'static str) -> Response {
    (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response()
}

/// The middleware: refuses what [`Guard::refuse`] refuses, and adds headers that keep the answers in this page.
pub async fn layer(State(guard): State<Guard>, request: Request, next: Next) -> Response {
    let mut response = match guard.refuse(&request) {
        Some(refused) => refused,
        None => next.run(request).await,
    };
    let headers = response.headers_mut();
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

#[cfg(test)]
#[path = "review_guard_tests.rs"]
mod tests;
