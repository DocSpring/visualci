//! `subscriptions/listen` on `/mcp` (sc-9996): the server says its tool list can change, and a listening client is
//! told at once that it changed, so a client listening again after a deploy fetches the new list. The stream ends after
//! the live streams' lifetime, and counts against their limits.

use laravel::testing::prelude::*;
use serde_json::json;

#[path = "support/mcp_listen.rs"]
mod support;
use support::{assert_ends_with_result, listen, messages, post, token};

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
    assert_ends_with_result(&messages);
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
