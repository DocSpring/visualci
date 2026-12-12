//! A deploy's `SIGTERM` ends an MCP `subscriptions/listen` stream at once, with its result, so the web pod's graceful
//! shutdown sees the request finish instead of cutting it off mid-response when the grace period runs out
//! (VISUALCI-PROD-SERVER-T, `domain::shutdown::sigterm`). Its own binary: `SIGTERM` is process-wide.

use std::time::{Duration, Instant};

use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Streams that would run for an hour.
fn long_streams() -> Application {
    app::testing::configure().with_env("VISUALCI_LIVE_STREAM_SECONDS", "3600").create()
}

/// A project's CI token.
async fn token() -> laravel::Result<String> {
    let org = fixtures::organization("listen-sigterm").await?;
    let project = fixtures::project(&org, "web").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok(token)
}

#[laravel::test(app = long_streams)]
async fn a_sigterm_ends_a_listen_stream_with_its_result(app: Application) -> laravel::Result<()> {
    let token = token().await?;
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let params = json!({ "_meta": meta, "notifications": { "toolsListChanged": true } });
    let body = json!({ "jsonrpc": "2.0", "id": 7, "method": "subscriptions/listen", "params": params });
    let listen = app
        .post("/mcp")
        .header("mcp-method", "subscriptions/listen")
        .header("authorization", format!("Bearer {token}"))
        .json(body)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2026-07-28");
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
    let messages: Vec<Value> = listened
        .text()
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .filter(|d| !d.trim().is_empty())
        .map(|d| serde_json::from_str(d.trim()).unwrap_or_else(|e| panic!("JSON ({e}): {d}")))
        .collect();
    let last = messages.last().expect("a final message");
    assert_eq!(last["id"], json!(7), "the listen ends with its result: {messages:?}");
    assert!(last.get("error").is_none(), "{messages:?}");
    Ok(())
}
