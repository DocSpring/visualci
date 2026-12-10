//! The renderers' own port (`http::renderer_port`): it passes their routes on to the main port without any forwarded
//! address, from loopback, and nothing else.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use app::http::renderer_port::{serve, serves};
use axum::extract::{ConnectInfo, Request};

/// What the main port saw: each request's path, its `X-Forwarded-For` and `Forwarded` headers, and its peer.
type Seen = Arc<Mutex<Vec<(String, Option<String>, Option<String>, SocketAddr)>>>;

/// A stand-in main port that records what reaches it, and the renderers' port in front of it: the latter's address.
async fn ports() -> (SocketAddr, Seen) {
    let seen: Seen = Arc::default();
    let record = Arc::clone(&seen);
    let main = axum::Router::new().fallback(move |ConnectInfo(peer): ConnectInfo<SocketAddr>, request: Request| {
        let record = Arc::clone(&record);
        async move {
            let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
            let entry = (request.uri().path().to_string(), header("x-forwarded-for"), header("forwarded"), peer);
            record.lock().unwrap().push(entry);
            "{\"ok\":true}"
        }
    });
    let main_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = main_listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(main_listener, main.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap();
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { serve(listener, upstream).await.unwrap() });
    (address, seen)
}

#[tokio::test]
async fn a_forwarded_address_sent_to_the_renderers_port_never_reaches_the_main_port() {
    let (address, seen) = ports().await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let answer = client
        .post(format!("http://{address}/internal/renderer/claim"))
        .header("x-forwarded-for", "140.82.112.1")
        .header("forwarded", "for=140.82.112.1")
        .header("x-real-ip", "140.82.112.1")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200);
    assert_eq!(answer.text().await.unwrap(), "{\"ok\":true}");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    let (path, forwarded_for, forwarded, peer) = &seen[0];
    assert_eq!(path, "/internal/renderer/claim");
    assert_eq!((forwarded_for, forwarded), (&None, &None), "no forwarded address is passed on");
    assert!(peer.ip().is_loopback(), "the main port sees loopback, never a trusted proxy: {peer}");
}

#[tokio::test]
async fn the_renderers_port_serves_no_other_route() {
    let (address, seen) = ports().await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for path in ["/webhooks/github", "/internal/renderer/metrics", "/mcp", "/api/v1/builds", "/g/org/project.json"] {
        let answer = client.post(format!("http://{address}{path}")).body("{}").send().await.unwrap();
        assert_eq!(answer.status(), 404, "{path}");
    }
    assert!(seen.lock().unwrap().is_empty(), "nothing reached the main port");
    let up = client.get(format!("http://{address}/up")).send().await.unwrap();
    assert_eq!(up.status(), 200);
}

#[test]
fn the_renderers_routes_are_matched_exactly() {
    assert!(serves("/internal/renderer/claim"));
    assert!(serves("/internal/renderer/renders/42/uploads"));
    assert!(serves("/internal/renderer/renders/01a25f7f-f9d6-75e6-a24b-fa24c638cfd4/complete"));
    for path in [
        "/internal/renderer/renders/../../../webhooks/github",
        "/internal/renderer/renders/%2e%2e/complete",
        "/internal/renderer/renders/42/complete/extra",
        "/internal/renderer/renders//complete",
        "/internal/renderer/renders/42/delete",
        "/internal/renderer/metrics",
        "/internal/renderer/claim/",
        "/up/../webhooks/github",
    ] {
        assert!(!serves(path), "{path}");
    }
}

/// Off unless set, and never on the main port itself: CI's journeys start the app on 5151, and a renderer port there
/// took it first (#730's first run).
#[tokio::test]
async fn the_renderers_port_is_off_by_default_and_never_takes_the_main_port() {
    let docs = app::config::docs_page();
    let row = docs.lines().find(|l| l.contains("`VISUALCI_RENDERER_PORT`")).expect("the setting is documented");
    assert!(row.contains("| `0` |") || row.contains("| 0 |"), "off by default: {row}");
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    app::http::renderer_port::listen(port, port);
    tokio::task::yield_now().await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(tokio::net::TcpListener::bind(("127.0.0.1", port)).await.is_ok(), "the main port is still free");
}

/// A main port that isn't listening (the server starting, or stopping as a deploy replaces its pod): the renderer is
/// told to try again (503, `Retry-After`), which it does, and nothing reports an error.
#[tokio::test]
async fn a_main_port_that_isnt_listening_asks_the_renderer_to_try_again() {
    // A port that was free a moment ago, now with nothing on it
    let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { serve(listener, upstream).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let answer = client.post(format!("http://{address}/internal/renderer/claim")).body("{}").send().await.unwrap();
    assert_eq!(answer.status(), 503);
    assert_eq!(answer.headers().get("retry-after").and_then(|v| v.to_str().ok()), Some("1"));
}
