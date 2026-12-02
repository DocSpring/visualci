# Spike: VisualCI on Laravel Rust (3 Dec 2026)

A throwaway app checking whether VisualCI's server can move to Laravel Rust (`laravel-rust =0.1.4`). The plan is in
`~/Notes/Agents/visual-regression/2026-12-03 Laravel Rust evaluation for VisualCI.md` and the storage it targets in
`docs/design-storage.md`. Run its test against an empty Postgres database:

```sh
DATABASE_URL=postgres://…/empty cargo test --test gates -- --nocapture
```

## Result: go

Both gates pass in `tests/gates.rs`, along with the queue and server-sent events checks.

1. **MCP under Laravel Rust.**
   - An MCP client registers, signs in, approves and swaps the code for a token, all through
     `oauth-provider-laravel` 0.1 from crates.io, unchanged.
   - It then calls rmcp 3.12's Streamable HTTP service, mounted with `route.any("/mcp", …)` behind `RequireToken` and
     the `OAuthTokens` guard.
   - `initialize`, `tools/list`, `whoami` and `get_build` answer. Without a token, the 401 challenge names the
     resource metadata.
2. **The data layer.**
   - Migrations create a slice of the new schema: organizations, memberships, projects, builds, snapshots,
     snapshot_pages, texts with lz4, build_groups, the `effective_snapshots` view, partial and BRIN indexes.
   - Models cover each table, plus a read-only model over the view.
   - `get_build` returns build #2's own changed snapshot and the two snapshots of group `a` it reads from build #1,
     shown as unchanged and sourced.
3. **A queued job.** A compare job on the database queue normalizes both sides with `snapshot-diff`, diffs them with
   `visualci-core`, stores both texts once by hash and writes one page row. It's dispatched from an API route and run
   by `queue:work --stop-when-empty`.
4. **Server-sent events.** `EventStream::channel` streams a build's status until it completes.
5. **VisualCI's crates drop in unchanged.** `visualci-core` and `snapshot-diff` are path dependencies, and
   `oauth-provider-laravel` comes from crates.io.

## How MCP is mounted

`src/http/mcp.rs` does it in about 40 lines:
- The handler takes Laravel's `Authenticated<User>` and `Grant` extractors, and then the raw `axum::extract::Request`.
- It puts the caller into the request's extensions and forwards the request to rmcp's service with
  `tower::ServiceExt::oneshot`.
- Tools read the caller back from `RequestContext`'s HTTP `Parts`, as today's server does.

**Gotcha: Laravel's context is task-local, and rmcp runs tools on tasks of its own.** Inside a tool, `db::query!`,
models and `config()` would panic. The handler also puts `laravel::context::Context::current()` into the extensions,
and each tool runs its database work in `context.scope(…)` (`in_app`). That's one helper, but every tool must use it.

## What fought the framework

| Issue | What happened | Work-around | Upstream |
| --- | --- | --- | --- |
| No Postgres arrays | A `text[]` column won't decode into `Vec<String>` (no `Decode`). A bound `Vec` isn't sent as an array, so `= ANY($1)` fails with "op ANY/ALL (array) requires array on right side" | `parent_commits` is `jsonb` (`Json<Vec<String>>`). Lookups spread the list with `IN ({...commits})`, one parameter per SHA (at most 201). Keep ancestry bounded | Worth an issue or PR: Postgres array columns and array binds |
| No composite primary keys | `build_groups (build_id, key)` can't be a model key (laravel/rust-framework#499) | `#[key]` on `build_id`, queried only, never `find`/`update` by key. Or give the table a surrogate `id` | #499 is open |
| Tower services under a route | No API to mount a Tower service or an `axum::Router`. It works through a handler, but the context has to be carried by hand (above) | `route.any` plus `oneshot` plus `Context` in extensions | Worth a PR: `route.service(path, svc)` that runs the service in the request's context |
| Test client | `.header("accept", …)` before `.json(…)` is overwritten: `.json` sets `Accept: application/json`, and rmcp answers 406 | Set the header after the body | Minor: worth an issue |
| UUIDs | `Uuid::now_v7()` isn't enabled (uuid's `v7` feature) | `laravel::str::uuid7()` | None |
| rmcp's `#[tool_router]` | A `dead_code` warning on the `tool_router` field | Allow it | None |

Things that worked without fuss:
- raw-SQL migrations with `unprepared()`, for views, partial indexes and `SET COMPRESSION lz4`;
- a model over a view;
- `Json<T>` columns;
- jobs holding models;
- `queue:work --stop-when-empty`;
- SSE;
- the bundled docs, which answered every question in this spike.

## Not covered by the spike (for the port)

- **Queue fairness per organization:** the database queue has none. Use separate queues per priority or our own
  claim query, as the render queue already does.
- **Live updates across web replicas:** decided on 3 Dec 2026: SSE only, with Postgres `LISTEN`/`NOTIFY` between
  replicas. The spike's SSE handler polls the database.
- **Debounced jobs** exist (`#[job(debounce_for = …)]`) and fit the GitHub check-run and PR-comment updates. They
  need a shared cache store (database or Redis).
- **The `jobs` table** has only an index on `queue`. Check the claim query's plan under load. Finished jobs are deleted.
- EXPLAIN on a seeded project (4k snapshots × 100 builds), from the storage design's checklist.

## Build time and binary size

See "Numbers" below (release builds on docspring-dev, from a clean `target/release`).
