//! Live updates over server-sent events (sc-8897, sc-8900): the web app's build and project pages, and the CLI's
//! `--wait`, each follow a stream instead of polling. Notifications come from Postgres LISTEN/NOTIFY ([`crate::live`]);
//! each stream passes on the ones for its build or project.
//!
//! - `GET /api/ui/live/orgs/{org}/projects/{project}`: a project page (the app host, the session). Its builds changed.
//! - `GET /api/ui/live/orgs/{org}/projects/{project}/builds/{number}`: a build page. The build, its snapshots or its
//!   pull request's changes changed.
//! - `GET /api/v1/live/builds/{id}`: the CLI's `--wait` (the API host, a token). Each event carries the build as `GET
//!   /api/v1/builds/{id}` answers it.
//!
//! Every stream starts with a `snapshot` event: the pages read their data again, and the CLI gets the build as it is
//! now. A browser that reconnects after a blip, or a CLI that starts after the build finished, has the current state at
//! once rather than waiting for the next change. After that, a burst of changes arrives as one `changed` (pages) or
//! `build` (CLI) event within [`COALESCE`]. When notifications may have been missed (the listener reconnected, or the
//! stream fell behind), the stream sends one too.
//!
//! Who may follow is who may read: the same [`Principal`] as the API and MCP (the session, `vcu_`/`vci_` tokens, and an
//! MCP client's `vca_` OAuth token for its own resource, `<mcp url>/mcp` with the `mcp` scope). A project token follows
//! only its own project's builds. A public project's pages can be followed by anyone, as they can be read; on the API,
//! a public project's builds by any person (as MCP's `get_build`), never by another project's token. Anything else is
//! a 404.
//!
//! Limits ([`crate::config::Live`], per web process): open streams per principal (or visitor's address), per build,
//! and in all. One past a limit is refused with a 429 and `Retry-After`, before the stream starts; the pages then poll
//! and the CLI polls. A stream holds no database connection while it waits: it reads only when it sends (the CLI's
//! events), at most [`READS`] at once, each on a pooled connection it gives back. It ends when the client goes away (the
//! response body is dropped, and its slot with it), after `VISUALCI_LIVE_STREAM_SECONDS` (the client reconnects, and
//! access is checked again), or at shutdown. A comment every [`KEEP_ALIVE`] keeps idle proxies from closing it.
//!
//! Proxies: the responses say `Cache-Control: no-cache, no-transform` (Cloudflare and Envoy don't compress or hold
//! them) and `X-Accel-Buffering: no`. The paths share the `/api/ui/live` and `/api/v1/live` prefixes, so a proxy can
//! give them a route without a response timeout.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use laravel::context::Context;
use laravel::db;
use laravel::http::sse::{Event, EventStream};
use laravel::http::{IntoResponse, Request, Response};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::stream::{Stream, stream};
use serde_json::json;
use tokio::sync::broadcast::{self, error::RecvError, error::TryRecvError};
use tokio::time::Instant;

use crate::auth::Principal;
use crate::config::Live;
use crate::live::{EVERYTHING, build_topic, project_topic};
use crate::models::{Build, Organization, Project};

/// How long a burst of changes is gathered into one event.
pub const COALESCE: Duration = Duration::from_millis(300);
/// The least time between two `changed` events on a page's stream. Each one makes every open page read its build (or
/// project) again, the whole of it, and a processing build changes many times a second: without a gap, a few open
/// tabs on a large build kept web reading it back to back (sc-10076). The first change still arrives within
/// [`COALESCE`]; the changes during the gap arrive as one event when it ends.
pub const PAGE_GAP: Duration = Duration::from_secs(3);
/// How often a quiet stream sends a comment (seconds), so idle proxies don't close it.
pub const KEEP_ALIVE: i64 = 15;
/// The most streams reading the database at once in one process: a burst that reaches every stream (the listener
/// reconnected) reads a few at a time instead of taking the web pool's connections.
pub const READS: usize = 4;
/// How long a client refused for a limit waits before it tries again.
pub const RETRY_AFTER_SECONDS: u32 = 30;

static READING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(READS);

/// The web app's streams, on the app host behind the session.
pub fn ui_routes(route: &mut Router) {
    route.get("/api/ui/live/orgs/{org}/projects/{project}", project_page);
    route.get("/api/ui/live/orgs/{org}/projects/{project}/builds/{number}", build_page);
}

/// The CLI's stream, under the API group (`/api`).
pub fn api_routes(route: &mut Router) {
    route.get("/v1/live/builds/{pid}", build_for_cli);
}

fn limits() -> Live {
    laravel::config().section::<Live>().clone()
}

pub(crate) fn lifetime(limits: &Live) -> Duration {
    Duration::from_secs(limits.stream_seconds.max(1))
}

/// `GET /api/ui/live/orgs/{org}/projects/{project}`
pub async fn project_page(
    principal: Result<Principal, laravel::Error>,
    Params((org, project)): Params<(String, String)>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(project) = page_project(principal.as_ref().ok(), &org, &project).await? else { return Ok(ui_not_found()) };
    let limits = limits();
    let slot = match STREAMS.take(&limits, &who(principal.as_ref().ok(), &request), None) {
        Ok(slot) => slot,
        Err(refused) => return Ok(too_many(&refused, ui_error)),
    };
    let rx = subscribe()?;
    Ok(sse(page_stream(rx, vec![project_topic(project.id)], COALESCE, PAGE_GAP, lifetime(&limits), slot)))
}

/// `GET /api/ui/live/orgs/{org}/projects/{project}/builds/{number}`
pub async fn build_page(
    principal: Result<Principal, laravel::Error>,
    Params((org, project, number)): Params<(String, String, i32)>,
    request: Request,
) -> laravel::Result<Response> {
    let Some(project) = page_project(principal.as_ref().ok(), &org, &project).await? else { return Ok(ui_not_found()) };
    let project_id = project.id;
    let build: Option<i64> =
        db::query!("SELECT id FROM builds WHERE project_id = {project_id} AND number = {number}").scalar().await?;
    let Some(build) = build else { return Ok(ui_not_found()) };
    let limits = limits();
    let slot = match STREAMS.take(&limits, &who(principal.as_ref().ok(), &request), Some(build)) {
        Ok(slot) => slot,
        Err(refused) => return Ok(too_many(&refused, ui_error)),
    };
    let rx = subscribe()?;
    Ok(sse(page_stream(rx, vec![build_topic(build)], COALESCE, PAGE_GAP, lifetime(&limits), slot)))
}

/// `GET /api/v1/live/builds/{id}`: the build as `GET /api/v1/builds/{id}` answers it, now (`snapshot`) and after
/// each change (`build`).
pub async fn build_for_cli(
    principal: Result<Principal, laravel::Error>,
    headers: HeaderMap,
    Params(pid): Params<Uuid>,
) -> laravel::Result<Response> {
    use crate::http::api::ApiError;
    let api = |e: ApiError| Response::new(axum::response::IntoResponse::into_response(e));
    let principal = match principal {
        Ok(principal) => principal,
        // An MCP client's OAuth token, for its own resource
        Err(_) => match crate::mcp::oauth_principal(bearer(&headers)).await {
            Some(Ok(principal)) => principal,
            Some(Err(_)) => return Ok(api(ApiError::unauthorized("invalid OAuth access token"))),
            None if bearer(&headers).is_some() => return Ok(api(ApiError::unauthorized("invalid token"))),
            None => return Ok(api(ApiError::unauthorized("missing token"))),
        },
    };
    let Some(build) = Build::query().filter(Build::pid.eq(pid)).first().await? else {
        return Ok(api(ApiError::not_found()));
    };
    let Some(project) = Project::find_live(build.project_id).await? else { return Ok(api(ApiError::not_found())) };
    if !cli_may_read(&principal, &project).await? {
        return Ok(api(ApiError::not_found()));
    }
    let Some(organization) = Organization::find(project.organization_id).await? else {
        return Ok(api(ApiError::not_found()));
    };
    let limits = limits();
    let slot = match STREAMS.take(&limits, &principal_key(&principal), Some(build.id)) {
        Ok(slot) => slot,
        Err(refused) => return Ok(too_many(&refused, |m| api(ApiError::too_many_requests(m)))),
    };
    let rx = subscribe()?;
    let context = Context::current().ok_or_else(|| laravel::Error::msg("no application context"))?;
    Ok(sse(cli_stream(rx, build.id, project, organization, context, lifetime(&limits), slot)))
}

/// A page's project, when the person may read it: a member's, or a public one for anyone (as the pages themselves).
async fn page_project(principal: Option<&Principal>, org: &str, slug: &str) -> laravel::Result<Option<Project>> {
    let Some(project) = crate::http::api::project_by_slugs(org, slug).await? else { return Ok(None) };
    if project.public {
        return Ok(Some(project));
    }
    match principal {
        Some(p) if p.role_in(&project).await?.is_some() => Ok(Some(project)),
        _ => Ok(None),
    }
}

/// Whether a CLI's principal may follow a build of `project`: its own project's token, a member, or any person for a
/// public project.
async fn cli_may_read(principal: &Principal, project: &Project) -> laravel::Result<bool> {
    if principal.role_in(project).await?.is_some() {
        return Ok(true);
    }
    Ok(project.public && principal.user().is_some())
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    oauth_provider::bearer(headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())).map(str::to_string)
}

/// Who a stream counts against: the person, the project token, or for a visitor the address they come from.
fn who(principal: Option<&Principal>, request: &Request) -> String {
    principal.map_or_else(|| format!("guest:{}", request.ip()), principal_key)
}

pub(crate) fn principal_key(principal: &Principal) -> String {
    match principal {
        Principal::User { user, .. } => format!("user:{}", user.id),
        Principal::Project { token_id, .. } => format!("project-token:{token_id}"),
    }
}

fn ui_not_found() -> Response {
    ui_error_status(StatusCode::NOT_FOUND, "not_found", "Resource was not found")
}

fn ui_error(message: String) -> Response {
    ui_error_status(StatusCode::TOO_MANY_REQUESTS, "too_many_requests", &message)
}

fn ui_error_status(status: StatusCode, kind: &str, description: &str) -> Response {
    Response::new(axum::response::IntoResponse::into_response((
        status,
        axum::Json(json!({ "error": kind, "description": description })),
    )))
}

/// A 429 with `Retry-After`, in the endpoint's error format.
fn too_many(refused: &Refused, respond: impl FnOnce(String) -> Response) -> Response {
    tracing::info!(limit = refused.limit, "live updates: a stream refused at its limit");
    let mut response = respond(refused.message());
    response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(RETRY_AFTER_SECONDS));
    response
}

/// This process's listener, started by the first stream.
fn subscribe() -> laravel::Result<broadcast::Receiver<String>> {
    let url = crate::live::database_url(&laravel::config())
        .ok_or_else(|| laravel::abort_with(503, "live updates aren't set up"))?;
    Ok(crate::live::subscribe(&url))
}

/// The stream as a response: no caching or transforming by proxies (Cloudflare and Envoy compress nothing marked
/// `no-transform`), no buffering (`X-Accel-Buffering: no`, which the framework sets), a comment every [`KEEP_ALIVE`] s,
/// and no end event, so the client reconnects when it ends.
fn sse<E: Into<Event> + 'static>(events: impl Stream<Item = E> + Send + 'static) -> Response {
    use laravel::time::ToSpan;
    let stream = EventStream::new(events).without_end_event().keep_alive(KEEP_ALIVE.seconds());
    let mut response = stream.into_response();
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache, no-transform"));
    response
}

/// Wait for the next burst of `topics` on `rx` (or of [`EVERYTHING`], or a stretch `rx` missed), and gather the rest
/// of it for `coalesce`. `false` once `until` has passed or the listener is gone.
pub async fn next_burst(
    rx: &mut broadcast::Receiver<String>,
    topics: &[String],
    coalesce: Duration,
    until: Instant,
) -> bool {
    loop {
        let relevant = match tokio::time::timeout_at(until, rx.recv()).await {
            Err(_) | Ok(Err(RecvError::Closed)) => return false,
            Ok(Err(RecvError::Lagged(_))) => true,
            Ok(Ok(topic)) => topic == EVERYTHING || topics.contains(&topic),
        };
        if relevant {
            break;
        }
    }
    // Gather the rest of the burst: whatever else arrives meanwhile is covered by this one event
    tokio::time::sleep(coalesce).await;
    while let Ok(_) | Err(TryRecvError::Lagged(_)) = rx.try_recv() {}
    true
}

/// A page's stream: `snapshot` at once, then `changed` for each burst, at most one every `gap`, until `lifetime` has
/// passed. It carries no data of its own: the page reads its data again, and each read checks access as usual.
pub fn page_stream(
    mut rx: broadcast::Receiver<String>,
    topics: Vec<String>,
    coalesce: Duration,
    gap: Duration,
    lifetime: Duration,
    slot: Slot,
) -> impl Stream<Item = Event> + Send + 'static {
    stream! {
        let _slot = slot;
        let until = Instant::now() + lifetime;
        yield Event::new("snapshot", "{}");
        while next_burst(&mut rx, &topics, coalesce, until).await {
            yield Event::new("changed", "{}");
            // Changes meanwhile wait in `rx` (or make it lag, which counts as one): the next burst picks them up.
            tokio::time::sleep_until((Instant::now() + gap.saturating_sub(coalesce)).min(until)).await;
        }
    }
}

/// The CLI's stream: the build now (`snapshot`), then after each burst (`build`), until `lifetime` has passed. Ends
/// early when the build is gone or can't be read.
fn cli_stream(
    mut rx: broadcast::Receiver<String>,
    build_id: i64,
    project: Project,
    organization: Organization,
    context: Context,
    lifetime: Duration,
    slot: Slot,
) -> impl Stream<Item = Event> + Send + 'static {
    stream! {
        let _slot = slot;
        let until = Instant::now() + lifetime;
        let topics = vec![build_topic(build_id)];
        let mut name = "snapshot";
        loop {
            let read = context.clone().scope(build_json(build_id, &project, &organization));
            match read.await {
                Ok(Some(json)) => yield Event::new(name, json),
                Ok(None) => break,
                Err(e) => {
                    tracing::warn!(error = %e, build_id, "live updates: couldn't read a build for its stream");
                    break;
                }
            }
            name = "build";
            if !next_burst(&mut rx, &topics, COALESCE, until).await {
                break;
            }
        }
    }
}

/// The build as the CI API answers it, as JSON; `None` once it's gone.
async fn build_json(build_id: i64, project: &Project, organization: &Organization) -> laravel::Result<Option<String>> {
    let _permit = READING.acquire().await.map_err(|e| laravel::Error::msg(e.to_string()))?;
    let Some(build) = Build::find(build_id).await? else { return Ok(None) };
    let response = crate::http::api::builds::BuildResponse::new(&build, project, organization)
        .with_blocked(&build, project, organization)
        .await?;
    Ok(Some(serde_json::to_string(&response).map_err(|e| laravel::Error::msg(e.to_string()))?))
}

/// Open streams in one process, for the limits.
#[derive(Clone, Default)]
pub struct Streams(Arc<Mutex<Open>>);

#[derive(Default)]
struct Open {
    total: usize,
    principals: HashMap<String, usize>,
    builds: HashMap<i64, usize>,
}

/// This process's streams.
pub static STREAMS: LazyLock<Streams> = LazyLock::new(Streams::default);

/// Which limit refused a stream.
#[derive(Debug, PartialEq, Eq)]
pub struct Refused {
    pub limit: &'static str,
    pub max: usize,
}

impl Refused {
    /// What a client is told: whose limit it reached, and to try again later.
    #[must_use]
    pub fn message(&self) -> String {
        let what = match self.limit {
            "principal" => "you already have",
            "build" => "this build already has",
            _ => "the server already has",
        };
        format!("{what} {} live streams open: try again later, or poll", self.max)
    }
}

/// One open stream's place in [`Streams`], given back when it's dropped (the stream ended or the client went away).
pub struct Slot {
    streams: Streams,
    principal: String,
    build: Option<i64>,
}

impl Streams {
    /// A slot for a stream of `principal`'s (following `build`, if it's a build's), unless a limit is reached.
    ///
    /// # Errors
    /// The limit that refused it.
    pub fn take(&self, limits: &Live, principal: &str, build: Option<i64>) -> Result<Slot, Refused> {
        let mut open = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if open.total >= limits.max_streams {
            return Err(Refused { limit: "total", max: limits.max_streams });
        }
        if open.principals.get(principal).copied().unwrap_or(0) >= limits.max_streams_per_principal {
            return Err(Refused { limit: "principal", max: limits.max_streams_per_principal });
        }
        if let Some(b) = build
            && open.builds.get(&b).copied().unwrap_or(0) >= limits.max_streams_per_build
        {
            return Err(Refused { limit: "build", max: limits.max_streams_per_build });
        }
        open.total += 1;
        *open.principals.entry(principal.to_string()).or_default() += 1;
        if let Some(b) = build {
            *open.builds.entry(b).or_default() += 1;
        }
        Ok(Slot { streams: self.clone(), principal: principal.to_string(), build })
    }

    /// How many streams are open.
    #[must_use]
    pub fn open(&self) -> usize {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).total
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = self.streams.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        open.total = open.total.saturating_sub(1);
        if let Some(n) = open.principals.get_mut(&self.principal) {
            *n -= 1;
            if *n == 0 {
                open.principals.remove(&self.principal);
            }
        }
        if let Some(b) = self.build
            && let Some(n) = open.builds.get_mut(&b)
        {
            *n -= 1;
            if *n == 0 {
                open.builds.remove(&b);
            }
        }
    }
}
