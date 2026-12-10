//! Every request's body has a deadline from its declared length (`http::body_deadline`): a body that stops arriving gets
//! a 408 within seconds, not the 30-second request limit's 503 with nothing logged (Sentry VISUALCI-PROD-SERVER-7).
//! Sent through the app's own router, since the test client sends whole bodies only.

use std::time::{Duration, Instant};

use app::http::body_deadline::allowance;
use axum::body::{Body, Bytes};
use futures_util::StreamExt;
use laravel::testing::prelude::*;
use tower::ServiceExt;

use crate::api_builds::project_token;

/// A POST to `path` with the token, declaring `declared` bytes of JSON and sending `body`.
fn post(path: &str, token: &str, declared: usize, body: Body) -> axum::extract::Request {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("content-length", declared.to_string())
        .body(body)
        .expect("a request");
    request.extensions_mut().insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([10, 0, 0, 1], 0))));
    request
}

/// The first bytes of a JSON body, then nothing.
fn stalled() -> Body {
    let first = futures_util::stream::once(async { Ok::<_, std::io::Error>(Bytes::from_static(b"{\"a\":")) });
    Body::from_stream(first.chain(futures_util::stream::pending()))
}

/// Send it through the app's router, addressed to the app's own host as the test client addresses its requests (MCP
/// refuses a host it doesn't serve before reading the body): its status, and how long it took.
async fn send(app: &Application, mut request: axum::extract::Request) -> (u16, Duration) {
    app.boot().await.expect("the app boots");
    let url = url::Url::parse(&app.config().app.url).expect("the app's URL");
    let host = url.host_str().expect("a host").to_string() + &url.port().map(|p| format!(":{p}")).unwrap_or_default();
    *request.uri_mut() = format!("{}://{host}{}", url.scheme(), request.uri()).parse().expect("a URI");
    request.headers_mut().insert("host", host.parse().expect("a header"));
    let started = Instant::now();
    let answer = tokio::time::timeout(Duration::from_secs(29), app.clone().into_router().oneshot(request))
        .await
        .expect("answered before the 30-second request limit")
        .unwrap_or_else(|never| match never {});
    (answer.status().as_u16(), started.elapsed())
}

#[laravel::test]
async fn a_stalled_body_on_the_api_gets_a_408_in_its_deadline(app: Application) -> laravel::Result<()> {
    let (token, _) = project_token("web").await?;
    let (status, took) = send(&app, post("/api/v1/builds", &token, 512, stalled())).await;
    assert_eq!(status, 408);
    assert!(took <= allowance(512) + Duration::from_secs(1), "{took:?}");
    Ok(())
}

/// MCP's upload_snapshots carries images in its JSON (at most 2 MB): a 1 MB body has 5.5 seconds.
#[laravel::test]
async fn a_stalled_upload_over_mcp_gets_a_408_in_its_deadline(app: Application) -> laravel::Result<()> {
    let (token, _) = project_token("web").await?;
    let declared = 1024 * 1024;
    let (status, took) = send(&app, post("/mcp", &token, declared, stalled())).await;
    assert_eq!(status, 408, "{took:?}");
    assert!(took >= allowance(0) && took <= allowance(declared) + Duration::from_secs(1), "{took:?}");
    Ok(())
}

fn with_webhook_secret() -> Application {
    app::testing::configure().with_env("VISUALCI_GITHUB_WEBHOOK_SECRET", "secret").create()
}

/// A big body arriving slowly but within the rate goes through: a 16 MB GitHub delivery over about 6.4 s, past the
/// grace and inside its 13 s, reaches the handler (which refuses its made-up signature).
#[laravel::test(app = with_webhook_secret)]
async fn a_big_body_within_the_rate_goes_through(app: Application) -> laravel::Result<()> {
    use laravel::time::ToSpan;
    const MB: usize = 1024 * 1024;
    // From GitHub's hook addresses, as current: GitHub's budget (outside them, a sender has 2 MB)
    laravel::cache::put("github:hook-addresses", vec!["10.0.0.0/24".to_string()], 7.days()).await?;
    laravel::cache::put("github:hook-addresses-at", laravel::now().timestamp().as_second(), 7.days()).await?;
    // Valid JSON: `{}`, then spaces
    let chunks = futures_util::stream::iter(0..16).then(|i| async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let mut chunk = vec![b' '; MB];
        if i == 0 {
            chunk[..2].copy_from_slice(b"{}");
        }
        Ok::<_, std::io::Error>(Bytes::from(chunk))
    });
    let mut request = post("/webhooks/github", "unused", 16 * MB, Body::from_stream(chunks));
    let signature = format!("sha256={}", "0".repeat(64));
    request.headers_mut().insert("x-hub-signature-256", signature.parse().expect("a header"));
    request.headers_mut().insert("x-github-event", "ping".parse().expect("a header"));
    let (status, took) = send(&app, request).await;
    assert!(took > allowance(0), "sent within the grace ({took:?}): it doesn't test the rate");
    assert_eq!(status, 401, "{took:?}");
    Ok(())
}
