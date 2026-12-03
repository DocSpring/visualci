---
title: How we rewrote VisualCI in Laravel Rust
description: VisualCI's server moved from Loco to Laravel Rust a few days after Laravel Rust's first beta. What we kept, what fought us (Postgres arrays, composite keys, MCP and the request context, WebSockets), and the fixes we sent upstream.
date: 2026-12-05
author: Nathan Broadbent
draft: true
---

VisualCI's server now runs on [Laravel Rust](https://laravel.com/rust). Taylor Otwell announced its first beta on 1 December 2026, and we started looking at it two days later. Until [TODO at cutover: the date production switched], VisualCI ran on [Loco](https://loco.rs) and SeaORM.

## Why Laravel Rust stood out

When I saw DHH rewrite Campfire in Rust, I started to get excited. [Campfire in Rust](https://github.com/basecamp/once-campfire-rust) is backwards compatible with the existing Rails app's database and sessions. So I started to think about what a Rust rewrite of DocSpring might look like, and I was even tempted to start porting some of Campfire's crates and modules to see how big the job would be.

We've also already started rewriting DocSpring's PDF engine in Rust, to get away from Prawn and some other unmaintained Ruby libraries we were using, and to fix a whole host of bugs to do with layout and formatting, especially in editable form fields.

That's the background to why the Laravel Rust announcement stood out to me so much. We had also already chosen [Loco](https://loco.rs) for our software search engine, [Talira](https://talira.ai), so I already had some history with Rust for web development. When I saw the list of features Laravel Rust was offering, I was very impressed, and I knew I had to try it out for VisualCI.

I probably won't rewrite the search engine in Laravel Rust, because it's already very far along and working well with Loco. But we'll see.

## Starting again before launch

VisualCI hadn't launched yet, so a rewrite was cheap: nobody had a setup we had to keep working, and we could start again with a fresh database. All of the code is open source, in [DocSpring/visualci](https://github.com/DocSpring/visualci), so you can read the new server in `app/` and compare it with the old one in the git history.

## What we kept

Most of VisualCI isn't the web server. The fingerprints, the image and text diffing, baseline matching, the CLI and the renderers that draw PDF pages are plain Rust crates (`visualci-core`, `snapshot-diff`, `visualci-cli`, `visualci-renderer`). None of them depended on Loco or SeaORM, so they moved over without changes. The framework is only the shell around them: routes, models, queues and commands.

The old server had about 26,600 lines of Rust, 44 migrations and 33 model files. We expected the models and the tests to take most of the time, since they were most of the code.

## Checks before porting

Before porting anything, we built a throwaway app with two checks. If either failed, we'd stay on Loco.

1. An MCP server under Laravel Rust. VisualCI's coding-agent interface is an MCP server built on [rmcp](https://github.com/modelcontextprotocol/rust-sdk), signed in with OAuth. The spike mounted rmcp's Streamable HTTP service at `/mcp`, behind the OAuth guard from our own [oauth-provider-laravel](https://crates.io/crates/oauth-provider-laravel) crate. A client registered, signed in, got a token and called the tools.
2. The data layer: migrations for a slice of the new schema, a model for each table, a model over a view, and a query that reads unchanged snapshots from an earlier build.

Both passed, along with a queued job and a stream of server-sent events. Laravel Rust's bundled docs answered every question we had during the spike.

The spike also gave us early build numbers. On our build machine, a clean release build of the spike took 77 seconds, against 125 seconds for the whole Loco server. Its stripped binary was 44.7 MB, against 41.8 MB for Loco. The spike was only a slice of the app, so the finished server's numbers are different: [TODO at cutover: clean release build time and stripped binary size of app/ on docspring-dev].

## The old server's answers were the contract

Every MCP tool and REST endpoint had to answer exactly as before, because the CLI, the GitHub Action and coding agents already call them. The old server's tests recorded the JSON it returned for each request. The new server's tests replay the same requests and check every answer recorded from the old server ([TODO at cutover: count of app/tests/golden on main]), field by field.

That made the port mostly mechanical. When an answer changed, the test showed which field and how, and we fixed the new code rather than the recording.

## What fought the framework

### Postgres arrays

A CI build stores its parent commits, and finding the nearest earlier build means a query like `commit_sha = ANY($1)`. Laravel Rust 0.1.4 couldn't read a `text[]` column into a `Vec<String>`, and a bound `Vec` wasn't sent as an array, so Postgres answered "op ANY/ALL (array) requires array on right side".

For now, the parent commits are a `jsonb` column, and the lookup spreads the list into `IN (...)` with one parameter per commit. We sent [laravel/rust-framework#527](https://github.com/laravel/rust-framework/pull/527), which adds `db::Array<T>`: it binds as a native Postgres array and reads one back, in raw SQL and as a model column.

### Composite primary keys

The new storage design records each unchanged group of snapshots once per build, in a `build_groups` table keyed by build and group. Laravel Rust models can't have a composite primary key yet ([#499](https://github.com/laravel/rust-framework/issues/499)). We put the model's key on `build_id` and only ever query the table, never find or update a row by its key.

### MCP tools and the request context

Laravel Rust keeps the current app, database connection and config in a task-local context. rmcp runs each tool call on a task of its own, so inside a tool, a query, a model or `config()` panicked: the context wasn't there.

Our handler puts the request's context into the request it forwards to rmcp, and each tool runs its database work inside that context. It's one helper, but every tool has to remember to use it. The fix belongs in the framework, so we sent [laravel/rust-framework#520](https://github.com/laravel/rust-framework/pull/520), which adds `routing::service`: a route served by any Tower service, called inside the request's context.

```rust
route.middleware(Authenticate).group(|route| {
    route.any("/mcp", service(mcp::server()));
});
```

[TODO at cutover: whether #520 and #527 are merged, and in which Laravel Rust release]

### Live updates without Laravel Cloud

The review page and the CLI's `--wait` follow a build as it's processed. Laravel Rust's bundled WebSocket server, Reverb, runs in a single process and is meant for local development. In production its docs point to managed Reverb on Laravel Cloud. VisualCI runs on our own Kubernetes cluster, so we use the framework's server-sent events instead, with Postgres `LISTEN`/`NOTIFY` to reach every replica. [TODO at cutover: confirm live updates over SSE shipped (sc-8897)]

## What we published

- [oauth-provider-laravel](https://crates.io/crates/oauth-provider-laravel) is an OAuth 2.1 server for MCP clients, as a Laravel Rust package, with PKCE, dynamic client registration, client ID metadata documents and token revocation. Version 0.1.1 added `OAUTH_AUTHORIZATION_ENDPOINT`, because VisualCI's issuer is the MCP host while its consent page is on the web app's host, where people are signed in.
- [snapshot-testing-laravel](https://github.com/DocSpring/snapshot-testing-laravel-rs) takes browser screenshots and HTML, JSON and text snapshots in `#[laravel::test]`, with optional review in VisualCI.
- We sent two pull requests to the framework: `routing::service` ([#520](https://github.com/laravel/rust-framework/pull/520)) and `db::Array` for Postgres arrays ([#527](https://github.com/laravel/rust-framework/pull/527)).

## What worked without fuss

In the spike, these worked the first time: raw-SQL migrations for a view, partial indexes and lz4 compression, a model over that view, JSON columns, jobs that hold models, the database queue with `queue:work`, and server-sent events.

If you build on Laravel Rust and want visual or snapshot tests for your app, that's what VisualCI does. Public open source projects get 1,000,000 credits a month free, and the [quick start](/docs/quick-start/) has the setup.
