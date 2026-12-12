//! What the `subscriptions/listen` tests share (mcp_listen.rs, and mcp_listen_sigterm.rs in its own binary): a token,
//! the request and its SSE messages.

use app::testing::fixtures;
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A project's CI token.
pub async fn token() -> laravel::Result<String> {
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

pub async fn post(app: &Application, token: &str, version: &str, body: Value) -> TestResponse {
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
pub async fn listen(app: &Application, token: &str) -> TestResponse {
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
pub fn messages(response: &TestResponse) -> Vec<Value> {
    response
        .text()
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .filter(|d| !d.trim().is_empty())
        .map(|d| serde_json::from_str(d.trim()).unwrap_or_else(|e| panic!("JSON ({e}): {d}")))
        .collect()
}

/// The listen's last message is its result (its id, 7), not an error.
pub fn assert_ends_with_result(messages: &[Value]) {
    let last = messages.last().expect("a final message");
    assert_eq!(last["id"], json!(7), "the listen ends with its result: {messages:?}");
    assert!(last.get("error").is_none(), "{messages:?}");
}
