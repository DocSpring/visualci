//! `subscriptions/listen` on `/mcp` (sc-9996): the server says its tool list can change, and a listening client is
//! told at once that it changed, so a client listening again after a deploy fetches the new list. The stream ends after
//! the live streams' lifetime, and counts against their limits.

use app::testing::fixtures;
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// Streams of one second, so a listen ends and its body can be read.
fn short_streams() -> Application {
    app::testing::configure().with_env("VISUALCI_LIVE_STREAM_SECONDS", "1").create()
}

/// No streams at all for anyone.
fn no_streams() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_LIVE_STREAM_SECONDS", "1")
        .with_env("VISUALCI_LIVE_MAX_STREAMS_PER_PRINCIPAL", "0")
        .create()
}

/// A project's CI token.
async fn token() -> laravel::Result<String> {
    let slug = format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..]);
    let org = fixtures::organization(&slug).await?;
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

async fn post(app: &Application, token: &str, version: &str, body: Value) -> TestResponse {
    let method = body["method"].as_str().unwrap_or_default().to_string();
    app.post("/mcp")
        .header("mcp-method", method)
        .header("authorization", format!("Bearer {token}"))
        .json(body)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", version)
        .await
}

/// A 2026-07-28 client's `subscriptions/listen` for the tool list.
async fn listen(app: &Application, token: &str) -> TestResponse {
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let params = json!({ "_meta": meta, "notifications": { "toolsListChanged": true } });
    post(
        app,
        token,
        "2026-07-28",
        json!({ "jsonrpc": "2.0", "id": 7, "method": "subscriptions/listen", "params": params }),
    )
    .await
}

/// Each `data:` message of an SSE body, as JSON.
fn messages(response: &TestResponse) -> Vec<Value> {
    response
        .text()
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .filter(|d| !d.trim().is_empty())
        .map(|d| serde_json::from_str(d.trim()).unwrap_or_else(|e| panic!("JSON ({e}): {d}")))
        .collect()
}

#[laravel::test(app = short_streams)]
async fn a_listening_client_hears_at_once_that_the_tool_list_changed(app: Application) -> laravel::Result<()> {
    let token = token().await?;

    // An older client's initialize: the server says its tool list can change
    let init = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } });
    let answer = post(&app, &token, "2025-11-25", init).await;
    answer.assert_ok();
    let text = answer.text();
    assert!(text.contains(r#""listChanged":true"#), "{text}");

    // A listen: acknowledged with the tool list only, told the list changed, then ended when its lifetime is up
    let listened = listen(&app, &token).await;
    listened.assert_ok().assert_header("content-type", "text/event-stream");
    let messages = messages(&listened);
    let methods: Vec<&str> = messages.iter().filter_map(|m| m["method"].as_str()).collect();
    assert_eq!(
        methods,
        ["notifications/subscriptions/acknowledged", "notifications/tools/list_changed"],
        "{messages:?}"
    );
    assert_eq!(messages[0]["params"]["notifications"], json!({ "toolsListChanged": true }), "{messages:?}");
    assert_eq!(messages[1]["params"]["_meta"]["io.modelcontextprotocol/subscriptionId"], json!(7), "{messages:?}");
    let last = messages.last().expect("a final message");
    assert_eq!(last["id"], json!(7), "the listen ends with its result: {messages:?}");
    assert!(last.get("error").is_none(), "{messages:?}");
    Ok(())
}

#[laravel::test(app = no_streams)]
async fn a_listen_past_the_live_streams_limit_is_refused(app: Application) -> laravel::Result<()> {
    let token = token().await?;
    let listened = listen(&app, &token).await;
    let messages = messages(&listened);
    let last = messages.last().unwrap_or_else(|| panic!("an answer: {}", listened.text()));
    let error = last["error"]["message"].as_str().unwrap_or_default();
    assert!(error.contains("live streams open"), "{messages:?}");
    assert!(!messages.iter().any(|m| m["method"] == "notifications/tools/list_changed"), "{messages:?}");
    Ok(())
}
