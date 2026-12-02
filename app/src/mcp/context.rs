//! Running MCP tools inside Laravel's request context.
//!
//! rmcp's Streamable HTTP service runs each tool call on a task of its own, where Laravel's task-local context (the
//! database connection, the container, the config) is gone. The `/mcp` handler puts the request's context into the
//! HTTP request's extensions ([`carry`]), and `call_tool` runs the tool inside it ([`of`]).
//!
//! A workaround until a framework release mounts a tower service on a route with the context in place
//! (laravel/rust-framework#520, `routing::service`). Once that's released, this module goes and `/mcp` mounts rmcp's
//! service directly.

use laravel::context::Context;
use rmcp::service::{RequestContext, RoleServer};

/// Put the current Laravel context into the request, for the tool calls rmcp makes from it.
pub fn carry(request: &mut axum::extract::Request) {
    if let Some(context) = Context::current() {
        request.extensions_mut().insert(context);
    }
}

/// The Laravel context of the HTTP request an MCP call came in on.
#[must_use]
pub fn of(rc: &RequestContext<RoleServer>) -> Option<Context> {
    rc.extensions.get::<axum::http::request::Parts>().and_then(|p| p.extensions.get::<Context>().cloned())
}
