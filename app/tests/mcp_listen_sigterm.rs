//! A deploy's `SIGTERM` ends an MCP `subscriptions/listen` stream at once, with its result, so the web pod's graceful
//! shutdown sees the request finish instead of cutting it off mid-response when the grace period runs out
//! (VISUALCI-PROD-SERVER-T, `domain::shutdown::sigterm`). Its own binary: `SIGTERM` is process-wide.

use std::time::{Duration, Instant};

use laravel::testing::prelude::*;

#[path = "support/mcp_listen.rs"]
mod support;
use support::{assert_ends_with_result, listen, messages, token};

/// Streams that would run for an hour.
fn long_streams() -> Application {
    app::testing::configure().with_env("VISUALCI_LIVE_STREAM_SECONDS", "3600").create()
}

#[laravel::test(app = long_streams)]
async fn a_sigterm_ends_a_listen_stream_with_its_result(app: Application) -> laravel::Result<()> {
    let token = token().await?;
    // Laravel's serve always handles SIGTERM (its graceful shutdown), so the signal never kills a web process; here
    // too, whatever the stream does.
    let _served = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("a SIGTERM handler");
    let listen = listen(&app, &token);
    let started = Instant::now();
    let sigterm = async {
        // Once the stream is open and waiting, the pod is told to stop.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let pid = std::process::id().to_string();
        let killed = std::process::Command::new("kill").args(["-TERM", &pid]).status().expect("kill runs");
        assert!(killed.success());
    };
    let (listened, ()) = tokio::time::timeout(Duration::from_secs(20), async { tokio::join!(listen, sigterm) })
        .await
        .expect("the listen ended after SIGTERM, not after its hour");
    assert!(started.elapsed() < Duration::from_secs(10), "it ended at once: {:?}", started.elapsed());
    listened.assert_ok();
    assert_ends_with_result(&messages(&listened));
    Ok(())
}
