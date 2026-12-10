//! The renderers' own port (`VISUALCI_RENDERER_PORT`: production's 5151; off unless set): it serves only the renderer
//! API's claim, upload and complete routes and `/up`, and passes each request to this server's main port over loopback,
//! without its `X-Forwarded-*`, `Forwarded` and `X-Real-IP` headers.
//!
//! A renderer runs untrusted PDFs. On the main port, a pod inside `VISUALCI_TRUSTED_PROXIES` can set `X-Forwarded-For`
//! to any address (a GitHub one included), so the trusted ranges had to leave the renderers' nodes out, and couldn't be
//! the whole pod network. On this port nothing it sends is believed: the forwarded headers are dropped, the request
//! reaches the main port from loopback, which is never a trusted proxy, and no other route is reachable. The network
//! policy then lets Envoy alone reach the main port and the renderers alone reach this one (`docs/deploy.md`).

use std::net::SocketAddr;

use axum::body::{Body, to_bytes};
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::response::{IntoResponse, Response};

/// A renderer's request body is a claim or a render's page list: well under this.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// Request headers never passed on: the forwarded ones (nothing a renderer says about addresses is believed) and the
/// hop-by-hop ones.
const DROPPED: &[&str] = &[
    "x-forwarded-for",
    "x-forwarded-proto",
    "x-forwarded-host",
    "x-forwarded-port",
    "x-forwarded-prefix",
    "forwarded",
    "x-real-ip",
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "content-length",
];

/// Start the renderers' port, passing requests to `upstream` (the main port, on loopback). Logs and gives up when the
/// port can't be bound: the main port still serves the renderers until the network policy closes it to them.
pub fn listen(port: u16, upstream: u16) {
    // Off, or the main port itself: a server started on that port must still get it
    if port == 0 || port == upstream {
        return;
    }
    tokio::spawn(async move {
        let address = SocketAddr::from(([0, 0, 0, 0], port));
        match tokio::net::TcpListener::bind(address).await {
            Ok(listener) => {
                if let Err(e) = serve(listener, upstream).await {
                    tracing::error!(error = %e, port, "the renderers' port stopped");
                }
            }
            Err(e) => {
                tracing::error!(error = %e, port, "couldn't listen on the renderers' port (VISUALCI_RENDERER_PORT)")
            }
        }
    });
}

/// Serve the renderers' port on `listener`, passing requests to `upstream` on loopback.
///
/// # Errors
/// When the server fails.
pub async fn serve(listener: tokio::net::TcpListener, upstream: u16) -> std::io::Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(std::io::Error::other)?;
    let app = axum::Router::new().fallback(move |request: Request| {
        let client = client.clone();
        async move { pass(&client, upstream, request).await }
    });
    axum::serve(listener, app).await
}

/// Whether the renderers' port serves `path`: `/up`, and the renderer API's routes a renderer calls, matched exactly
/// (no `..`, no escapes), so no other route of the main port can be reached through it. The metrics are the scraper's,
/// on the main port.
#[must_use]
pub fn serves(path: &str) -> bool {
    if path == "/up" || path == "/internal/renderer/claim" {
        return true;
    }
    let Some(rest) = path.strip_prefix("/internal/renderer/renders/") else { return false };
    let Some((id, action)) = rest.split_once('/') else { return false };
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && matches!(action, "uploads" | "complete")
}

async fn pass(client: &reqwest::Client, upstream: u16, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if !serves(parts.uri.path()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(body) = to_bytes(body, MAX_BODY).await else { return StatusCode::PAYLOAD_TOO_LARGE.into_response() };
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    let url = format!("http://127.0.0.1:{upstream}{path}");
    let headers = kept(&parts.headers);
    let sent = client.request(parts.method, url).headers(headers).body(body).send().await;
    let answer = match sent {
        Ok(answer) => answer,
        // Nothing listening on the main port: the server is starting, or stopping as a deploy replaces its pod
        // (VISUALCI-PROD-SERVER-Q, 10 Dec 2026). A renderer tries again after a 503; the pod's health check on the main
        // port catches one that stays down, so this is no error.
        Err(e) if e.is_connect() => {
            tracing::warn!(error = %e, "the main port isn't listening: the renderer is asked to try again");
            return unavailable();
        }
        Err(e) => {
            tracing::error!(error = %e, "the renderers' port couldn't reach the main port");
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let status = answer.status();
    let mut headers = kept(answer.headers());
    headers.remove(axum::http::header::CONTENT_LENGTH);
    let Ok(bytes) = answer.bytes().await else { return StatusCode::BAD_GATEWAY.into_response() };
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

/// 503 with `Retry-After: 1`: the main port will be back in a moment, or another pod answers.
fn unavailable() -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, [(axum::http::header::RETRY_AFTER, "1")]).into_response()
}

/// `headers` without the [`DROPPED`] ones.
fn kept(headers: &HeaderMap) -> HeaderMap {
    let mut kept = headers.clone();
    for name in DROPPED {
        kept.remove(HeaderName::from_static(name));
    }
    kept
}
