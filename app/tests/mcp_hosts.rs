//! The MCP endpoint answers on the MCP host. rmcp refuses hosts it wasn't told about (DNS rebinding protection) with a
//! 403 "Host header is not allowed", so the host `VISUALCI_MCP_URL` names must be on its list. A file of its own: the
//! MCP service is built once per process, from the first test's settings.

use app::models::{Organization, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

fn hosts() -> Application {
    app::testing::configure()
        .with_envs([
            ("VISUALCI_SITE_URL", "https://visualci.test"),
            ("VISUALCI_APP_URL", "https://app.visualci.test"),
            ("VISUALCI_API_URL", "https://api.visualci.test"),
            ("VISUALCI_MCP_URL", "https://mcp.visualci.test"),
        ])
        .create()
}

#[laravel::test(app = hosts)]
async fn mcp_answers_on_the_mcp_host(app: Application) -> laravel::Result<()> {
    let email = format!("{}@example.com", laravel::str::uuid7());
    let user = create!(User { pid: laravel::str::uuid7(), name: "owner", email: email, staff: false }).await?;
    let org = create!(Organization { pid: laravel::str::uuid7(), slug: "acme", name: "Acme" }).await?;
    app::testing::fixtures::member(&org, &user, "admin").await?;
    let token = format!("vcu_{}", laravel::str::uuid7().simple());
    let (hash, short, owner) = (app::models::token_hash(&token), token[..6].to_string(), user.id);
    db::query!(
        "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({owner}, 'agent', {hash}, {short}, now(), now())"
    )
    .insert()
    .await?;

    let initialize = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }
    });
    let response = app
        .post("/mcp")
        .header("host", "mcp.visualci.test")
        .header("authorization", format!("Bearer {token}"))
        // After the body: `json` sets `accept: application/json`, and MCP's Streamable HTTP wants both.
        .json(initialize.clone())
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let body = response.json().clone();
    assert!(body["result"]["serverInfo"].is_object(), "{body}");

    // A host that isn't ours is still refused, by the host check before rmcp sees it.
    let response = app
        .post("/mcp")
        .header("host", "evil.example.com")
        .header("authorization", format!("Bearer {token}"))
        .json(initialize)
        .header("accept", "application/json, text/event-stream")
        .await;
    assert!(response.status().is_client_error(), "{}", response.status());
    Ok(())
}
