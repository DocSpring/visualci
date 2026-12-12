//! `subscriptions/listen` (MCP 2026-07-28), for `notifications/tools/list_changed` (sc-9996). An MCP client fetches the
//! tool list when it connects, so a session that's been running since before a deploy doesn't see the tools it added.
//! Our server is stateless: no process remembers a client, so none can tell it later that the list changed. A listening
//! client holds a stream open instead, and a deploy ends it: the client listens again on a new process, which tells it
//! at once that the list changed, and the client fetches the new one. A listen that isn't across a deploy costs the
//! client one extra `tools/list`.
//!
//! A deploy's `SIGTERM` ends every stream at once (`domain::shutdown::sigterm`), with its result: the request finishes
//! within the pod's graceful shutdown, instead of being cut off at its end with the response half sent
//! (VISUALCI-PROD-SERVER-T), and the client listens again on a new process sooner.
//!
//! The stream counts against the live streams' limits (`crate::http::live`: per web process, per principal), and ends
//! after their lifetime (`VISUALCI_LIVE_STREAM_SECONDS`), so the client listens again and its access is checked again.

use rmcp::{ErrorData, model::SubscriptionFilter, service::SubscriptionContext};

use crate::http::live::{STREAMS, lifetime, principal_key};

/// What a listener may follow: the tool list. The server has no prompts or resources.
pub(super) fn accepted() -> SubscriptionFilter {
    SubscriptionFilter::builder().tools_list_changed().build()
}

/// One listener's stream: `tools/list_changed` at once, then nothing until the client goes away or the stream's
/// lifetime is up.
pub(super) async fn run(context: SubscriptionContext) -> Result<(), ErrorData> {
    // rmcp runs the handler on a task of its own: run it in the HTTP request's Laravel context, whose config it reads
    match super::context::of(context.request_context()) {
        Some(c) => c.scope(stream(context)).await,
        None => Err(ErrorData::internal_error("no Laravel context for this MCP request", None)),
    }
}

async fn stream(context: SubscriptionContext) -> Result<(), ErrorData> {
    let limits = laravel::config().section::<crate::config::Live>().clone();
    let Some(principal) = super::principal_of(context.request_context()) else {
        return Err(ErrorData::invalid_request("no principal for this MCP request", None));
    };
    let _slot = STREAMS
        .take(&limits, &principal_key(&principal), None)
        .map_err(|refused| ErrorData::invalid_request(refused.message(), None))?;
    if context.accepted().tools_list_changed == Some(true) {
        // The client may have fetched its list from a process that's since been replaced by a deploy
        context.sink().notify_tool_list_changed().await.map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
    }
    tokio::select! {
        () = context.cancelled() => {}
        () = tokio::time::sleep(lifetime(&limits)) => {}
        () = crate::domain::shutdown::sigterm() => {}
    }
    Ok(())
}
