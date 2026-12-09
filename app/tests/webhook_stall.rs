//! A GitHub delivery whose body never arrives is answered with a 408 inside the body deadline, not held for the
//! 30-second request limit (Sentry VISUALCI-PROD-SERVER-7, 9 Dec 2026: Cloudflare passed on a `delete` delivery's
//! headers and never its body). The handler reads the body itself: the framework's request extractor would read it
//! first, with no deadline. Called on the handler, since the test client sends whole bodies only.

use std::time::{Duration, Instant};

use app::config::{GithubApp, Limits};
use app::forge::webhook_body::MAX_BODY_SECONDS;
use app::forge::webhooks::receive;
use laravel::testing::prelude::*;

/// A delivery's headers, then a body that never comes.
fn stalled_delivery(declared: Option<usize>) -> axum::extract::Request {
    let pending = futures_util::stream::pending::<Result<axum::body::Bytes, std::io::Error>>();
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/webhooks/github")
        .header("x-hub-signature-256", format!("sha256={}", "0".repeat(64)))
        .header("x-github-event", "delete")
        .header("x-github-delivery", "stalled")
        .header("content-type", "application/json");
    if let Some(n) = declared {
        request = request.header("content-length", n.to_string());
    }
    let mut request = request.body(axum::body::Body::from_stream(pending)).expect("a request");
    request.extensions_mut().insert(axum::extract::ConnectInfo(std::net::SocketAddr::from(([140, 82, 112, 1], 0))));
    request
}

#[laravel::test]
async fn a_delivery_whose_body_never_arrives_gets_a_408_not_the_request_limit(
    _app: Application,
) -> laravel::Result<()> {
    let limits = laravel::config().get::<Limits>().cloned().expect("the limits");
    let github = GithubApp { app_id: None, private_key_base64: None, webhook_secret: Some("secret".into()) };
    // A small declared body has a 5-second deadline; none declared, the longest
    for (declared, deadline) in [(Some(512), 5), (None, MAX_BODY_SECONDS)] {
        let started = Instant::now();
        let answer = tokio::time::timeout(
            Duration::from_secs(deadline + 5),
            receive(&github, &limits, stalled_delivery(declared)),
        )
        .await
        .unwrap_or_else(|_| {
            panic!("{declared:?}: held past its {deadline} s body deadline: the body was read without one")
        });
        let status = match answer {
            Ok(response) => response.status().as_u16(),
            Err(e) => e.status().as_u16(),
        };
        assert_eq!(status, 408, "{declared:?}");
        assert!(started.elapsed() <= Duration::from_secs(deadline + 1), "{declared:?}: {:?}", started.elapsed());
    }
    Ok(())
}
