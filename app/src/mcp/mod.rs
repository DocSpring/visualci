//! The MCP server at `/mcp` (Streamable HTTP, stateless), for coding agents. It can do everything the web app and
//! the CI API can, except buy credits (a person adds a card and decides what to spend): organizations, projects and
//! their settings, project tokens, builds (create, upload, finalize), the comparison of each snapshot page by page
//! (base, head and diff images, regions, text diffs), snapshot history, and reviews, down to single pages.
//!
//! Who a request acts for is an [`auth::Principal`](crate::auth::Principal): a person (an MCP client's OAuth token, or
//! a personal access token `vcu_...`) or a project token (`vci_...`, that one project).

pub mod admin;
pub mod args;
pub mod context;
pub mod images;
pub mod schema;

use std::sync::OnceLock;

use axum::response::{IntoResponse, Response};
use base64::Engine;
use laravel::db;
use rmcp::{
    ErrorData, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock as Content, Implementation, ServerCapabilities, ServerConfig},
    service::{RequestContext, RoleServer},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde_json::json;
use tower::ServiceExt;

use self::args::*;
use crate::auth::{Principal, Role};
use crate::domain::{self, build_settings::BuildSettings, builds::Invalid, comments, detail, snapshots as snaps};
use crate::http::api::builds::{BuildResponse, app_url, renderer_version};
use crate::models::{Build, Organization, Project, Snapshot};
use crate::storage::BlobStore;

const INSTRUCTIONS: &str = "VisualCI compares the PDFs, screenshots and images a test suite produces with approved \
baselines, page by page. After a CI run: `list_builds`, then `get_build` for the changed snapshots, then \
`get_snapshot` to look at a changed snapshot's pages (base, head and diff images, the changed regions, and the page's \
text diff). Fix the code when a change is a regression. Approve with `review` (or `review_page` for one page) only \
when the person you work for asked for the change. You can also run a comparison yourself (`create_build`, \
`upload_snapshots`, `finalize_build`), manage organizations, projects, settings and tokens, and read each organization's plan and usage. \
Delete a project (`delete_project`) only when the person you work for asked you to. \
To set VisualCI up in a CI provider or test tool, or write visualci.yml, read the matching skill with `get_skill` first. Choosing a plan and paying are left to a person. Projects are named `org/project`; with a project token you can leave `project` out. \
`whoami` lists the newest builds waiting for a review (`list_builds` with `waiting_for_review` lists a project's): \
on a repository that pushes straight to main, review your push's build there. \
When something about VisualCI got in your way (a confusing error, a missing feature, a bug you worked around), send it \
with support_send, action feedback.";

/// At most this many pages' images go into one `get_snapshot` answer, unless pages are named.
const DEFAULT_IMAGE_PAGES: usize = 3;
/// The most pages `get_snapshot` includes images for in one answer, whatever `pages` asks for.
const MAX_IMAGE_PAGES: usize = 6;
/// At most this many bytes of files in one `upload_snapshots` call (after base64 decoding).
const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
pub struct VisualCi {
    tool_router: ToolRouter<Self>,
}

impl Default for VisualCi {
    fn default() -> Self {
        Self::new()
    }
}

/// An enum's snake_case name, as the spec spells the choices.
fn choice<T: serde::Serialize>(v: Option<&T>) -> Option<String> {
    v.and_then(|v| serde_json::to_value(v).ok()).and_then(|v| v.as_str().map(str::to_string))
}

fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![Content::text(message.into())])
}

/// How long one tool call may take. `/mcp` keeps the framework's 30-second limit on every request (an unbounded route
/// on a public endpoint would let stuck calls pile up and hold the web workers), so a call is stopped a little before
/// it and answered with a tool error that says so: the request ends with an answer, never a cut connection and a
/// reported "the request took longer than 30s to handle" (VISUALCI-PROD-SERVER-7, a download_build that waited 50
/// seconds). Every tool that waits for something waits for less than this ([`MAX_WAIT`]).
pub const TOOL_DEADLINE: std::time::Duration = std::time::Duration::from_secs(25);

/// The longest any tool waits for work in the background (an archive, a build still comparing), inside
/// [`TOOL_DEADLINE`] with room for the work around the wait.
pub const MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// When an MCP request reached [`handle`] (or the admin endpoint's), before rmcp read its body: the tool deadline
/// counts from here, so a large upload's transfer time comes out of it rather than pushing the request past the 30
/// second limit.
#[derive(Clone, Copy, Debug)]
pub struct Started(pub std::time::Instant);

/// When the MCP request a call came in on started ([`Started`]); now, if it wasn't recorded.
#[must_use]
pub fn started(rc: &rmcp::service::RequestContext<rmcp::RoleServer>) -> std::time::Instant {
    rc.extensions
        .get::<axum::http::request::Parts>()
        .and_then(|p| p.extensions.get::<Started>())
        .map_or_else(std::time::Instant::now, |s| s.0)
}

/// What happens to a call still running at its deadline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PastDeadline {
    /// Stopped: a call that only reads (get_build, get_snapshot, contact_sheet) has nothing to finish, and left running
    /// it would keep its memory and its slot for nobody (5 Dec 2026: retried calls stacked up on web pods).
    Stop,
    /// Carried on to the end in the background, so nothing is left half done (a build marked processing with no job, a
    /// review approved with its GitHub check not yet updated). It keeps its slot until it ends.
    Finish,
}

impl PastDeadline {
    /// For a tool by its annotations: a read-only tool is stopped, any other finishes. download_build is read-only for
    /// its caller but writes a download row and then queues its job, so it finishes.
    pub(crate) fn of(tool: Option<&rmcp::model::Tool>) -> Self {
        match tool {
            Some(t)
                if t.name != "download_build"
                    && t.annotations.as_ref().and_then(|a| a.read_only_hint) == Some(true) =>
            {
                Self::Stop
            }
            _ => Self::Finish,
        }
    }
}

/// How many MCP tool calls one web process runs at once (`VISUALCI_MCP_CONCURRENCY`, 8 by default). A call that finds
/// none free within [`SLOT_WAIT`] is answered "busy" without starting. One heavy call can take a few hundred MB, so
/// this, times the heaviest call, is what bounds a pod's memory: on 5 Dec 2026 a client retrying a call reconnected to
/// each pod straight after it restarted, and both web pods were OOM-killed together, again and again.
fn tool_slots() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOTS: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> = std::sync::LazyLock::new(|| {
        let n = std::env::var("VISUALCI_MCP_CONCURRENCY").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0);
        std::sync::Arc::new(tokio::sync::Semaphore::new(n.unwrap_or(8)))
    });
    &SLOTS
}

/// The admin endpoint's own slots: two, apart from [`tool_slots`], so staff can still use the ops tools when ordinary
/// calls have taken every slot, which is when they're needed.
fn admin_slots() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOTS: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(2)));
    &SLOTS
}

/// Which slots a call takes: an ordinary tool's, or the admin endpoint's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slots {
    Tools,
    Admin,
}

/// How long a busy answer asks the client to wait before calling again: long enough for most calls to end, so a
/// retrying agent backs off instead of adding to the queue.
pub const BUSY_RETRY_SECS: u64 = 15;

/// How long a call waits for a free slot before it's answered "busy".
pub const SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Answer a tool call within [`TOOL_DEADLINE`] of its request's start, in one of this process's slots
/// ([`tool_slots`]). The call runs on a task of its own. Past the deadline the client gets a tool error saying so, and
/// the call is stopped or finishes in the background, as `past` says. Callers run `call` inside the request's Laravel
/// context.
pub(crate) async fn within_deadline(
    name: &str,
    started: std::time::Instant,
    slots: Slots,
    past: PastDeadline,
    call: impl std::future::Future<Output = Result<rmcp::model::CallToolResponse, ErrorData>> + Send + 'static,
) -> Result<rmcp::model::CallToolResponse, ErrorData> {
    let limit = (started + TOOL_DEADLINE).saturating_duration_since(std::time::Instant::now());
    let pool = match slots {
        Slots::Tools => tool_slots(),
        Slots::Admin => admin_slots(),
    };
    within(pool, limit, name, past, call).await
}

async fn within(
    slots: &std::sync::Arc<tokio::sync::Semaphore>,
    limit: std::time::Duration,
    name: &str,
    past: PastDeadline,
    call: impl std::future::Future<Output = Result<rmcp::model::CallToolResponse, ErrorData>> + Send + 'static,
) -> Result<rmcp::model::CallToolResponse, ErrorData> {
    use tracing::Instrument as _;
    let Ok(Ok(slot)) = tokio::time::timeout(SLOT_WAIT.min(limit), slots.clone().acquire_owned()).await else {
        tracing::warn!(tool = name, "an MCP tool call found no free slot; answered busy");
        count(&TOOL_BUSY, name);
        return Ok(rmcp::model::CallToolResponse::Complete(tool_error(format!(
            "VisualCI is busy with other MCP calls on this server, so {name} didn't start and nothing was done. Wait \
             {BUSY_RETRY_SECS} seconds before calling it again, and ask for less at once if you can."
        ))));
    };
    // In the request's span, so what the tool logs carries the request's tags (Laravel's context doesn't bring it).
    // A call that finishes after its answer was sent logs its error itself: nobody else sees it. The slot is freed
    // when the call ends or is stopped, not when the answer is sent.
    let tool = name.to_owned();
    let call = crate::held_slot::scope(slot, async move {
        let result = call.await;
        if let Err(e) = &result {
            tracing::warn!(tool, error = %e.message, "an MCP tool call failed");
        }
        result
    })
    .instrument(tracing::Span::current());
    let mut task = tokio::spawn(call);
    match tokio::time::timeout(limit, &mut task).await {
        Ok(Ok(result)) => return result,
        // A panic is reported by Sentry's panic integration; the caller gets no details of it.
        Ok(Err(_)) => return Err(internal(format!("the {name} call stopped unexpectedly"))),
        Err(_) => {}
    }
    // Not an error report: the caller has its answer, and the line says which tool was slow. The counter is what's
    // alerted on, when it happens often.
    record_tool_timeout(name);
    let secs = TOOL_DEADLINE.as_secs();
    let message = match past {
        PastDeadline::Stop => {
            task.abort();
            tracing::warn!(tool = name, "an MCP tool call ran out of time; stopped");
            format!(
                "{name} didn't finish within {secs} seconds, so it was stopped and this answer comes without its \
                 result. Ask for less at once (fewer pages, a smaller limit, a glob), or try again later."
            )
        }
        PastDeadline::Finish => {
            // Dropping the handle detaches the task; it doesn't cancel it.
            tracing::warn!(tool = name, "an MCP tool call ran out of time; it carries on in the background");
            format!(
                "{name} didn't finish within {secs} seconds, so this answer comes without its result. The call \
                 carries on in the background and finishes what it started: check what it did (get_build, \
                 list_builds) before calling it again, or ask for less at once."
            )
        }
    };
    Ok(rmcp::model::CallToolResponse::Complete(tool_error(message)))
}

/// MCP tool calls answered "busy" because every slot was taken: `visualci_mcp_tool_busy_total` in the metrics.
static TOOL_BUSY: std::sync::Mutex<std::collections::BTreeMap<String, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

fn count(counts: &std::sync::Mutex<std::collections::BTreeMap<String, u64>>, tool: &str) {
    let mut counts = counts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    *counts.entry(tool.to_owned()).or_default() += 1;
}

/// The tool calls this process answered "busy", by tool, since it started.
#[must_use]
pub fn tool_busy() -> Vec<(String, u64)> {
    let counts = TOOL_BUSY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    counts.iter().map(|(tool, n)| (tool.clone(), *n)).collect()
}

/// MCP tool calls stopped at [`TOOL_DEADLINE`] by this process, by tool: `visualci_mcp_tool_timeouts_total` in the
/// metrics (`/internal/renderer/metrics`), alerted on when one tool's count rises by more than 3 in an hour.
static TOOL_TIMEOUTS: std::sync::Mutex<std::collections::BTreeMap<String, u64>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Count a tool call stopped at its deadline. Callers pass only the names of tools that exist (`unknown` otherwise), so
/// the metric's labels stay few.
pub fn record_tool_timeout(tool: &str) {
    count(&TOOL_TIMEOUTS, tool);
}

/// The tool calls this process stopped at their deadline, by tool, since it started.
#[must_use]
pub fn tool_timeouts() -> Vec<(String, u64)> {
    let counts = TOOL_TIMEOUTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    counts.iter().map(|(tool, n)| (tool.clone(), *n)).collect()
}

/// Page positions in the order asked, each once.
fn dedup_pages(asked: &[i32]) -> Vec<i32> {
    let mut seen = std::collections::HashSet::new();
    asked.iter().copied().filter(|p| seen.insert(*p)).collect()
}

/// The pages get_snapshot leaves images out for, by position: past [`MAX_IMAGE_PAGES`] of an asked-for `pages` list,
/// or, by default, the changed pages it didn't include.
fn images_left_out(asked: Option<&[i32]>, changed: &[i32], wanted: &[i32]) -> Vec<i32> {
    match asked {
        Some(asked) => dedup_pages(asked).into_iter().skip(MAX_IMAGE_PAGES).collect(),
        None => changed.iter().filter(|p| !wanted.contains(p)).copied().collect(),
    }
}

/// The seconds download_build waits for its archive: `wait` (10 by default), at most [`MAX_WAIT`]. The second value
/// says so when it asked for more.
fn download_wait(wait: Option<u64>) -> (std::time::Duration, Option<String>) {
    let most = MAX_WAIT.as_secs();
    match wait {
        Some(asked) if asked > most => (
            MAX_WAIT,
            Some(format!("wait is at most {most} seconds (a request ends after 30): waited {most}, not {asked}")),
        ),
        Some(asked) => (std::time::Duration::from_secs(asked), None),
        None => (std::time::Duration::from_secs(10), None),
    }
}

fn internal(e: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(e.to_string(), None)
}

/// A JSON value with every object's keys in order. This app's JSON maps keep insertion order, and agents (and the
/// golden files) read the answers as they've always been: keys sorted.
fn sorted(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            serde_json::Value::Object(entries.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        serde_json::Value::Array(items) => serde_json::Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// A tool's structured answer, keys sorted ([`sorted`]).
fn structured(value: serde_json::Value) -> CallToolResult {
    CallToolResult::structured(sorted(value))
}

/// A domain call's client mistake as a tool error, the server's as an internal error.
fn outcome<T>(r: domain::builds::Outcome<T>) -> Result<Result<T, CallToolResult>, ErrorData> {
    match r {
        Ok(v) => Ok(Ok(v)),
        Err(Ok(Invalid::Message(m) | Invalid::Conflict(m))) => Ok(Err(tool_error(m))),
        Err(Err(e)) => Err(internal(e)),
    }
}

/// Who sent the request (the handler put it in the HTTP request's extensions).
fn principal_of(rc: &RequestContext<RoleServer>) -> Option<Principal> {
    rc.extensions.get::<axum::http::request::Parts>().and_then(|p| p.extensions.get::<Principal>().cloned())
}

fn user_id(rc: &RequestContext<RoleServer>) -> Option<i64> {
    principal_of(rc).and_then(|p| p.user().map(|u| u.id))
}

/// Kind, fingerprint and content type of an uploaded file. Only a text's fingerprint (its SHA-256) is worked out here:
/// nothing is parsed or decoded in this process (docs/design.md: customer PDFs are parsed only on the render node).
/// Images and PDFs are registered by their hash alone (sc-8999), and the server fingerprints them in processing (an
/// image) or takes the renderer's fingerprint once it's drawn (a PDF).
fn classify(filename: Option<&str>, bytes: &[u8]) -> (&'static str, Option<String>, &'static str) {
    if bytes.starts_with(b"%PDF") {
        return ("document", None, "application/pdf");
    }
    let ext = filename.and_then(|f| f.rsplit('.').next()).unwrap_or("").to_ascii_lowercase();
    let image_type = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ if bytes.starts_with(b"\x89PNG") => Some("image/png"),
        _ if bytes.starts_with(b"\xff\xd8\xff") => Some("image/jpeg"),
        _ => None,
    };
    if let Some(content_type) = image_type {
        return ("image", None, content_type);
    }
    let format = visualci_core::snapshot_text::Format::detect(None, None, filename);
    ("text", Some(visualci_core::sha256_hex(bytes)), format.content_type())
}

/// `let Some(x) = ... else return tool_error` for the `Result<Result<T, String>, ErrorData>` helpers.
macro_rules! need {
    ($e:expr) => {
        match $e.await? {
            Ok(v) => v,
            Err(message) => return Ok(tool_error(message)),
        }
    };
}

/// `?` for a domain call that answers `Ok(Err(message))` for the caller's mistake.
macro_rules! refuse {
    ($e:expr) => {
        match $e.await.map_err(internal)? {
            Ok(v) => v,
            Err(message) => return Ok(tool_error(message)),
        }
    };
}

// The tools, by group, after the macros they use (a `macro_rules!` is in scope only below it).
mod tools_account;
mod tools_builds;
mod tools_reviews;
mod tools_snapshots;
mod tools_uploads;

impl VisualCi {
    #[must_use]
    pub fn new() -> Self {
        let mut tool_router = Self::account_tools()
            + Self::builds_tools()
            + Self::snapshots_tools()
            + Self::reviews_tools()
            + Self::uploads_tools();
        schema::normalize_router(&mut tool_router);
        Self { tool_router }
    }

    async fn organization_of(project: &Project) -> Result<Organization, ErrorData> {
        Organization::find_or_fail(project.organization_id).await.map_err(internal)
    }

    /// The caller's role in a project's organization: a person's membership; a project token acts for its own project
    /// as a member would (sends builds, reviews, comments), never as an admin (no tokens, settings or members: a CI
    /// secret that leaks must not mint itself new tokens or loosen the project's checks).
    async fn role_in(rc: &RequestContext<RoleServer>, project: &Project) -> Result<Option<Role>, ErrorData> {
        match principal_of(rc) {
            Some(p) => p.role_in(project).await.map_err(internal),
            None => Ok(None),
        }
    }

    /// `Err(message)` unless the caller's role is at least `needed`.
    async fn need_role(
        rc: &RequestContext<RoleServer>,
        project: &Project,
        needed: Role,
        what: &str,
    ) -> Result<Result<(), String>, ErrorData> {
        let role = Self::role_in(rc, project).await?;
        if role.is_some_and(|r| r >= needed) {
            return Ok(Ok(()));
        }
        let who = match needed {
            Role::Admin => "an admin",
            Role::Member => "a member (not read-only)",
            Role::Read => "a member",
        };
        Ok(Err(format!(
            "only {who} of the organization can {what}; you're {}",
            role.map_or("not a member", Role::as_str)
        )))
    }

    /// Whether the caller may take this review action in the project ([`domain::approvers::may_review`]): the
    /// project's approver lists, and whether its token may approve. The role a review needs is checked first.
    async fn may_review(
        rc: &RequestContext<RoleServer>,
        project: &Project,
        action: &str,
    ) -> Result<Result<(), String>, ErrorData> {
        use domain::approvers::Actor;
        let actor = match principal_of(rc) {
            Some(Principal::Project { .. }) => Actor::ProjectToken,
            Some(Principal::User { user, via: crate::auth::Via::Admin { .. } }) if user.staff => Actor::Staff,
            Some(principal @ Principal::User { .. }) => {
                let Some(role) = principal.role_in(project).await.map_err(internal)? else {
                    return Ok(Err("you're not a member of this project's organization".into()));
                };
                Actor::Person { user_id: principal.user().map_or(0, |u| u.id), role }
            }
            None => return Ok(Err("missing token".into())),
        };
        domain::approvers::may_review(project, actor, action).await.map_err(internal)
    }

    /// The project a tool works on: `org/project`, or the project token's own project.
    async fn project(rc: &RequestContext<RoleServer>, arg: Option<&str>) -> Result<Result<Project, String>, ErrorData> {
        let Some(principal) = principal_of(rc) else { return Ok(Err("missing token".into())) };
        match principal {
            Principal::Project { project_id, .. } => {
                let p = Project::find_or_fail(project_id).await.map_err(internal)?;
                if let Some(arg) = arg {
                    let own = format!("{}/{}", Self::organization_of(&p).await?.slug, p.slug);
                    // `org/project` with the organization's slug now or one it had before (resolved to it by id)
                    let same = match arg.split_once('/') {
                        Some((org, project)) => {
                            project == p.slug
                                && Organization::by_slug(org)
                                    .await
                                    .map_err(internal)?
                                    .is_some_and(|o| o.id == p.organization_id)
                        }
                        None => arg == p.slug,
                    };
                    if !same {
                        return Ok(Err(format!("this project token is for {own}, not {arg}")));
                    }
                }
                Ok(Ok(p))
            }
            Principal::User { .. } => {
                let Some(arg) = arg else {
                    return Ok(Err("name the project as `org/project` (list_organizations lists them)".into()));
                };
                let Some((org_slug, project_slug)) = arg.split_once('/') else {
                    return Ok(Err(format!("name the project as `org/project`, not {arg:?}")));
                };
                let not_found = || Err(format!("no project {arg} that you can see"));
                let Some(p) = crate::http::api::project_by_slugs(org_slug, project_slug).await.map_err(internal)?
                else {
                    return Ok(not_found());
                };
                // A public project (the demo) can be read by anyone; writes still need a role (`need_role`).
                if !p.public && principal.role_in(&p).await.map_err(internal)?.is_none() {
                    return Ok(not_found());
                }
                Ok(Ok(p))
            }
        }
    }

    /// How a review was made besides its person, for "Approved by Claude Code for Ada".
    fn via(rc: &RequestContext<RoleServer>) -> domain::reviews::Via {
        let parts = rc.extensions.get::<axum::http::request::Parts>();
        let header = parts
            .and_then(|p| p.headers.get("x-agent"))
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().chars().take(100).collect::<String>())
            .filter(|v| !v.is_empty());
        let peer = rc.peer.peer_info().map(|i| {
            let c = &i.client_info;
            format!("{} {}", c.name, c.version).trim().chars().take(100).collect::<String>()
        });
        let agent = header.or(peer).filter(|a| !a.is_empty());
        match principal_of(rc) {
            Some(Principal::User {
                via: crate::auth::Via::OAuth { client_id } | crate::auth::Via::Admin { client_id },
                ..
            }) => {
                let client = parts.and_then(|p| p.extensions.get::<ClientName>()).map(|c| c.0.clone());
                domain::reviews::Via { source: "oauth", client: client.or(Some(client_id)), agent, token: None }
            }
            Some(Principal::User { via: crate::auth::Via::Token { name, .. }, .. }) => {
                domain::reviews::Via { source: "personal_token", client: None, agent, token: Some(name) }
            }
            Some(Principal::Project { token_name, .. }) => {
                domain::reviews::Via { source: "project_token", client: None, agent, token: Some(token_name) }
            }
            _ => domain::reviews::Via { source: "personal_token", client: None, agent, token: None },
        }
    }

    /// Who's commenting: an agent (an MCP call), acting for its person or project token.
    fn author(rc: &RequestContext<RoleServer>) -> comments::Author {
        let via = Self::via(rc);
        comments::Author {
            user_id: user_id(rc),
            agent: Some(via.agent.or(via.client).unwrap_or_else(|| "an agent".to_string())),
        }
    }

    /// Each project's branches with open comment threads: `[{project, branch, open}]`.
    async fn open_threads(projects: &[Project]) -> Result<Vec<serde_json::Value>, ErrorData> {
        let mut out = Vec::new();
        for p in projects {
            let org = Self::organization_of(p).await?.slug;
            for (branch, open) in comments::open_by_branch(p.id).await.map_err(internal)? {
                out.push(json!({ "project": format!("{org}/{}", p.slug), "branch": branch, "open": open }));
            }
        }
        Ok(out)
    }

    /// An organization as `get_organization` (and the API's `GET /api/v1/organizations/{org}`) answers it, for a caller
    /// with `role` there. A project token sees its own project and the organization's plan and usage: not the members
    /// (their emails) or the other projects.
    ///
    /// # Errors
    /// On a database error.
    pub async fn organization_json(
        org: &Organization,
        role: &str,
        principal: &Principal,
    ) -> Result<serde_json::Value, ErrorData> {
        let only = match principal {
            Principal::Project { project_id, .. } => Some(*project_id),
            _ => None,
        };
        let mut list = Vec::new();
        for p in Self::projects_of(org.id).await? {
            if only.is_some_and(|id| id != p.id) {
                continue;
            }
            let last = match domain::builds::recent(p.id, None, false, 1).await.map_err(internal)?.first() {
                Some(b) => Some(Self::build_json(&p, b, true).await?),
                None => None,
            };
            list.push(json!({ "project": format!("{}/{}", org.slug, p.slug), "name": p.name, "last_build": last }));
        }
        let usage = domain::credits::usage(org).await.map_err(internal)?;
        // The usage history names other projects' builds.
        let history: Vec<serde_json::Value> = if only.is_some() {
            Vec::new()
        } else {
            let org_id = org.id;
            db::query!(
                "SELECT amount, kind, reference, \
                   to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"+00:00\"') AS created_at \
                 FROM credit_transactions \
                 WHERE organization_id = {org_id} AND kind IN ('build', 'render', 'gallery') ORDER BY id DESC LIMIT 50"
            )
            .select()
            .await
            .map_err(internal)?
            .iter()
            .map(|t| {
                json!({
                    "credits": -t.try_get::<i64>("amount").unwrap_or_default(),
                    "kind": t.try_get::<String>("kind").ok(),
                    "reference": t.try_get::<Option<String>>("reference").ok().flatten(),
                    "created_at": t.try_get::<String>("created_at").ok(),
                })
            })
            .collect()
        };
        let user_pid = principal.user().map(|u| u.pid);
        let setup = crate::auth::setup::state(org.id, user_pid).await.map_err(internal)?;
        let admin = role == "admin";
        let members = if only.is_some() {
            Vec::new()
        } else {
            crate::auth::invitations::members_json(org.id, admin).await.map_err(internal)?
        };
        let pending =
            if admin { crate::auth::invitations::pending(org.id).await.map_err(internal)? } else { Vec::new() };
        Ok(json!({
            "slug": org.slug, "name": org.name, "role": role, "usage": usage, "members": members,
            "invitations": pending, "billing_url": format!("{}/{}/billing", app_url(), org.slug), "projects": list,
            "usage_history": history, "setup": setup,
        }))
    }

    /// An organization the caller may see, with the caller's role as text: `admin`, `member` or `read`, or `project`
    /// for a project token's own organization.
    async fn org(
        rc: &RequestContext<RoleServer>,
        slug: &str,
    ) -> Result<Result<(Organization, String), String>, ErrorData> {
        let Some(principal) = principal_of(rc) else { return Ok(Err("missing token".into())) };
        let not_found = || Err(format!("no organization {slug} that this token can see"));
        let Some(org) = Organization::by_slug(slug).await.map_err(internal)? else {
            return Ok(not_found());
        };
        match principal {
            Principal::User { user, .. } => match Self::role_of(org.id, user.id).await? {
                Some(role) => Ok(Ok((org, role.as_str().to_string()))),
                None => Ok(not_found()),
            },
            Principal::Project { project_id, .. } => {
                let project = Project::find_or_fail(project_id).await.map_err(internal)?;
                if project.organization_id == org.id { Ok(Ok((org, "project".into()))) } else { Ok(not_found()) }
            }
        }
    }

    /// A person's role in an organization.
    async fn role_of(organization_id: i64, user_id: i64) -> Result<Option<Role>, ErrorData> {
        let role: Option<String> = db::query!(
            "SELECT role FROM memberships WHERE organization_id = {organization_id} AND user_id = {user_id}"
        )
        .scalar()
        .await
        .map_err(internal)?;
        Ok(role.as_deref().and_then(Role::parse))
    }

    /// A person's organizations, by slug.
    async fn organizations_of(user_id: i64) -> Result<Vec<Organization>, ErrorData> {
        db::query!(
            "SELECT o.* FROM organizations o JOIN memberships m ON m.organization_id = o.id \
             WHERE m.user_id = {user_id} ORDER BY o.slug"
        )
        .select_as()
        .await
        .map_err(internal)
    }

    /// An organization's projects, by slug.
    async fn projects_of(organization_id: i64) -> Result<Vec<Project>, ErrorData> {
        Project::live()
            .filter(Project::organization_id.eq(organization_id))
            .order_by(Project::slug.asc())
            .get()
            .await
            .map_err(internal)
    }

    /// What the caller runs as, for whoami: the token's name, or the MCP client's.
    fn via_json(rc: &RequestContext<RoleServer>) -> serde_json::Value {
        let Some(principal) = principal_of(rc) else { return serde_json::Value::Null };
        // The words reviews record (`domain::reviews::Via::source`).
        let client = principal.client();
        let source = match client.source {
            "mcp" => "oauth",
            "token" => "personal_token",
            other => other,
        };
        match client.token_name {
            Some(name) => json!({ "source": source, "token_name": name }),
            None => {
                let parts = rc.extensions.get::<axum::http::request::Parts>();
                let name = parts.and_then(|p| p.extensions.get::<ClientName>()).map(|c| c.0.clone());
                json!({ "source": source, "client_name": name.or(client.client_id) })
            }
        }
    }

    /// For someone whose projects have no builds yet: the public demo project and its newest build, to look at with
    /// `get_build` and `get_snapshot` before sending anything.
    async fn demo_if_new(reachable: &[Project]) -> Result<Option<serde_json::Value>, ErrorData> {
        let ids: Vec<i64> = reachable.iter().map(|p| p.id).collect();
        if !ids.is_empty() && Build::query().filter(Build::project_id.is_in(ids)).exists().await.map_err(internal)? {
            return Ok(None);
        }
        let (org, slug) = (domain::demo::ORG, domain::demo::PROJECT);
        let Some(demo) = crate::http::api::project_by_slugs(org, slug).await.map_err(internal)? else {
            return Ok(None);
        };
        if !demo.public {
            return Ok(None);
        }
        let newest = domain::builds::recent(demo.id, None, false, 20)
            .await
            .map_err(internal)?
            .into_iter()
            .find(|b| b.conclusion.as_deref() == Some("changes"));
        Ok(Some(json!({
            "project": format!("{org}/{slug}"),
            "build": newest.as_ref().map(|b| b.number),
            "url": format!("{}/{org}/{slug}", app_url()),
            "note": "Your projects have no builds yet. This public demo shows what a review looks like: try get_build and get_snapshot on it (read-only).",
        })))
    }

    /// A build in a list (sc-8891): only what tells builds apart, its counts (as words and as numbers) and whether
    /// it's blocked. get_build has the rest.
    async fn build_line(
        organization: &Organization,
        project: &Project,
        b: &Build,
        waits: bool,
    ) -> Result<serde_json::Value, ErrorData> {
        let stats = domain::builds::stats(b);
        let counts = [
            (stats.changed, "changed"),
            (stats.added, "added"),
            (stats.removed, "removed"),
            (stats.failed, "failed"),
            (stats.pending, "pending"),
        ];
        let parts: Vec<String> = counts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
        // "unchanged" only for a build that finished comparing: one still receiving (or failed) compared nothing yet.
        let changes = match (parts.is_empty(), b.state.as_str()) {
            (false, _) => parts.join(", "),
            (true, "completed") => "unchanged".to_string(),
            (true, _) => "not compared".to_string(),
        };
        // Out of credits: why it wasn't compared, and what fixes it (null when it isn't blocked).
        let blocked = BuildResponse::new(b, project, organization)
            .with_blocked(b, project, organization)
            .await
            .map_err(internal)?
            .blocked;
        let mut v = json!({
            "number": b.number,
            "branch": b.branch,
            "commit": b.commit_sha,
            "pr_number": b.pr_number,
            "state": b.state,
            "conclusion": b.conclusion,
            "review_state": b.review_state,
            "waiting_for_review": waits,
            "changes": changes,
            "stats": {
                "changed": stats.changed, "added": stats.added, "removed": stats.removed,
                "unchanged": stats.unchanged, "failed": stats.failed,
            },
            "blocked": blocked,
            "url": format!("{}/{}/{}/builds/{}", app_url(), organization.slug, project.slug, b.number),
            "created_at": b.created_at.to_string(),
        });
        if b.name != "default" {
            v["name"] = json!(b.name);
        }
        if b.mode != "ci" {
            v["mode"] = json!(b.mode);
        }
        // Why it failed, as a code (`timed_out`, `aborted`, `out_of_credits`, ...), and `timed_out: true` for a build
        // closed because nothing arrived for its project's receive timeout, so it isn't taken for another failure.
        if b.error_code.is_some() {
            v["error_code"] = json!(b.error_code);
        }
        if domain::builds::shown_state(b) == "timed_out" {
            v["timed_out"] = json!(true);
        }
        Ok(v)
    }

    async fn find_build(project: &Project, build: &str) -> Result<Option<Build>, ErrorData> {
        domain::builds::find_by_ref(project.id, build).await.map_err(internal)
    }

    /// The build's snapshot with this name: on the given platform, or on its only platform when none is given. The
    /// error says which platforms the name has when it's ambiguous or the platform is wrong. Snapshots the build reads
    /// from an earlier build count.
    async fn find_snapshot(build: &Build, name: &str, platform: &str) -> Result<Result<Snapshot, String>, ErrorData> {
        // An id from `get_build` names one snapshot of the build.
        if let Ok(pid) = laravel::str::Uuid::parse_str(name) {
            return Ok(snaps::in_build(build.id, pid)
                .await
                .map_err(internal)?
                .ok_or_else(|| format!("no snapshot {name} in build {}", build.number)));
        }
        let all = snaps::named_in_build(build.id, name).await.map_err(internal)?;
        if let Some(s) = all.iter().find(|s| s.platform == platform) {
            return Ok(Ok(s.clone()));
        }
        let platforms: Vec<&str> = all.iter().map(|s| s.platform.as_str()).collect();
        Ok(match (platform.is_empty(), platforms.as_slice()) {
            (_, []) => Err(format!("no snapshot {name:?} in build {}", build.number)),
            (true, [_]) => Ok(all[0].clone()),
            (true, many) => Err(format!(
                "{name:?} is in build {} on several platforms ({}): pass platform",
                build.number,
                many.join(", ")
            )),
            (false, found) => Err(format!(
                "{name:?} isn't in build {} on platform {platform:?}; it is on {}",
                build.number,
                found
                    .iter()
                    .map(|p| if p.is_empty() { "no platform".to_string() } else { format!("{p:?}") })
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        })
    }

    /// A build as the tools show it. `member` is false for someone outside the organization reading a public
    /// project, who doesn't see where a local build ran.
    async fn build_json(project: &Project, build: &Build, member: bool) -> Result<serde_json::Value, ErrorData> {
        let organization = Self::organization_of(project).await?;
        let response = BuildResponse::new(build, project, &organization)
            .with_blocked(build, project, &organization)
            .await
            .map_err(internal)?;
        let mut v = serde_json::to_value(response).map_err(internal)?;
        v["name"] = json!(build.name);
        v["branch"] = json!(build.branch);
        v["commit"] = json!(build.commit_sha);
        v["pr_number"] = json!(build.pr_number);
        v["mode"] = json!(build.mode);
        // Whether `review` can act on it now (it has finished comparing; review also waits up to a minute).
        v["reviewable"] = json!(domain::builds::reviewable(build));
        v["environment"] = json!(build.environment);
        v["environment_info"] = domain::builds::environment_info_for(build, member);
        v["created_at"] = json!(build.created_at.to_string());
        // Who reviewed it and how: a person in the web app, or an agent for its person, or a project token.
        v["reviews"] = json!(domain::reviews::shown(build.id, 10).await.map_err(internal)?);
        // A large suite's groups (sc-8868): which matched their baselines' files; never `groups`, a paged rollup.
        if let Some(g) = domain::groups::summary(build).await.map_err(internal)? {
            v["suite_groups"] = json!({ "whole_suite_same_files": g["manifest_matched"], "same_files_as_base":
                g["unchanged_group_keys"], "files_changed": g["changed_groups"], "snapshots_carried":
                g["unchanged_snapshots"], "base_build": g["same_as_build"] });
        }
        // Closed because nothing arrived for the project's receive timeout (`error_code` says so too).
        if domain::builds::shown_state(build) == "timed_out" {
            v["timed_out"] = json!(true);
        }
        Ok(v)
    }

    /// The newest builds of these projects whose changes wait for a review, at most 10: on a repository that pushes
    /// straight to the default branch, nothing else would remind the agent that pushed.
    /// A local build waits only for the person whose run it was (`user`; a project token sees none).
    async fn waiting_for_review(reachable: &[Project], user: Option<i64>) -> Result<Vec<serde_json::Value>, ErrorData> {
        let ids: Vec<i64> = reachable.iter().map(|p| p.id).collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let pending: Vec<Build> = Build::query()
            .filter(Build::project_id.is_in(ids) & Build::review_state.eq("pending"))
            .order_by(Build::id.desc())
            .limit(100)
            .get()
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|b| domain::builds::waits_for(b, user))
            .take(10)
            .collect();
        let mut out = Vec::new();
        for b in pending {
            let Some(project) = reachable.iter().find(|p| p.id == b.project_id) else { continue };
            let org = Self::organization_of(project).await?.slug;
            out.push(json!({
                "project": format!("{org}/{}", project.slug), "build": b.number, "branch": b.branch,
                "commit": b.commit_sha,
                "url": format!("{}/{org}/{}/builds/{}", app_url(), project.slug, b.number),
            }));
        }
        Ok(out)
    }

    /// The build changed: its forge check, PR comment and live updates follow; and the older builds a review
    /// superseded, and the pull request builds whose only changes it approved.
    async fn changed(build: &Build) -> Result<Vec<i64>, ErrorData> {
        crate::events::BuildChanged { build_id: build.id }.dispatch().await.map_err(internal)?;
        let superseded = domain::reviews::supersede_older(build).await.map_err(internal)?;
        let mut settled = domain::inherited::settle_on_approval(build).await.map_err(internal)?;
        settled.extend(domain::inherited::unsettle_on_rejection(build).await.map_err(internal)?);
        for id in superseded.iter().chain(&settled) {
            crate::events::BuildChanged { build_id: *id }.dispatch().await.map_err(internal)?;
        }
        Ok(superseded)
    }
}

/// A subdomains function's refusal (`abort_with(422 | 409 | 429, message)`) as the tool's error, with its message;
/// anything else is an internal error.
fn refusal(e: laravel::Error) -> Result<String, ErrorData> {
    if e.status().is_client_error() { Ok(e.to_string()) } else { Err(internal(e)) }
}

/// The OAuth client's display name, when the request came through one (for "Approved by Claude Code for Ada").
#[derive(Clone, Debug)]
pub struct ClientName(pub String);

#[tool_handler(router = self.tool_router)]
impl ServerHandler for VisualCi {
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        rc: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let tool = self.tool_router.get(&request.name).cloned();
        if let Some(refused) = tool.as_ref().and_then(|t| unknown_arguments(t, request.arguments.as_ref())) {
            return Ok(refused);
        }
        let mut request = request;
        if let Some(t) = &tool {
            coerce_numbers(t, request.arguments.as_mut());
        }
        // rmcp runs the tool on a task of its own: run it in the HTTP request's Laravel context.
        let in_app = context::of(&rc);
        // Only a tool that exists names itself in the timeout counter.
        let name = tool.as_ref().map_or_else(|| "unknown".to_string(), |t| t.name.to_string());
        let started = started(&rc);
        let past = PastDeadline::of(tool.as_ref());
        let this = self.clone();
        let call = async move {
            this.tool_router.call(rmcp::handler::server::tool::ToolCallContext::new(&this, request, rc)).await
        };
        let result = match in_app {
            Some(c) => within_deadline(&name, started, Slots::Tools, past, c.scope(call)).await,
            None => Err(internal("no Laravel context for this MCP request")),
        };
        explain_arguments(tool.as_ref(), result)
    }

    fn get_info(&self) -> ServerConfig {
        let mut capabilities = ServerCapabilities::builder().enable_tools().build();
        // Standard Support (standardsupport.dev): level 1, feedback only.
        let mut support = serde_json::Map::new();
        support.insert("level".into(), json!(1));
        capabilities.extensions = Some([("dev.standardsupport/support".to_string(), support)].into_iter().collect());
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("visualci", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// rmcp answers arguments it can't read with serde's message alone ("missing field `build`"). Add the tool's real
/// fields and an example call, so an agent can fix its call without listing the tools again.
pub(crate) fn explain_arguments(
    tool: Option<&rmcp::model::Tool>,
    result: Result<rmcp::model::CallToolResponse, rmcp::ErrorData>,
) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
    let (Some(tool), Ok(rmcp::model::CallToolResponse::Complete(mut r))) = (tool, result.clone()) else {
        return result;
    };
    let Some(message) = r.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()) else {
        return result;
    };
    if r.is_error != Some(true) || !message.starts_with("failed to deserialize parameters:") {
        return result;
    }
    r.content[0] = Content::text(format!("{message}\n\n{}", arguments_help(tool)));
    Ok(rmcp::model::CallToolResponse::Complete(r))
}

/// Arguments the tool doesn't take are refused, never ignored: a misspelled or made-up argument (a `comment` on a tool
/// that has none) would otherwise do nothing without a word, and the caller would believe it had. The refusal names
/// them and lists what the tool takes.
pub(crate) fn unknown_arguments(
    tool: &rmcp::model::Tool,
    arguments: Option<&serde_json::Map<String, serde_json::Value>>,
) -> Option<rmcp::model::CallToolResponse> {
    let empty = serde_json::Map::new();
    let properties = tool.input_schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    let mut unknown: Vec<&str> =
        arguments?.keys().map(String::as_str).filter(|k| !properties.contains_key(*k)).collect();
    if unknown.is_empty() {
        return None;
    }
    unknown.sort_unstable();
    let list = unknown.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
    let message = format!("{} doesn't take {list}.\n\n{}", tool.name, arguments_help(tool));
    Some(rmcp::model::CallToolResponse::Complete(CallToolResult::error(vec![Content::text(message)])))
}

/// Numbers sent as strings (`"500"` for an integer argument) are read as numbers: an agent whose copy of the tool's
/// schema is older, or that quotes everything, would otherwise get "expected u32" and have to try again. Only for
/// arguments whose schema says integer or number (and not also string), and only strings that are numbers; anything
/// else is left for the usual error naming the argument.
pub(crate) fn coerce_numbers(
    tool: &rmcp::model::Tool,
    arguments: Option<&mut serde_json::Map<String, serde_json::Value>>,
) {
    let Some(arguments) = arguments else { return };
    let empty = serde_json::Map::new();
    let properties = tool.input_schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    for (name, value) in arguments.iter_mut() {
        let Some(schema) = properties.get(name) else { continue };
        if let Some(kind) = numeric(schema) {
            if let Some(n) = value.as_str().and_then(|s| parse_number(s, kind)) {
                *value = n;
            }
        } else if schema_types(schema).contains(&"array")
            && let Some(kind) = schema.get("items").and_then(numeric)
            && let Some(items) = value.as_array_mut()
        {
            for item in items {
                if let Some(n) = item.as_str().and_then(|s| parse_number(s, kind)) {
                    *item = n;
                }
            }
        }
    }
}

fn schema_types(schema: &serde_json::Value) -> Vec<&str> {
    match schema.get("type") {
        Some(serde_json::Value::String(t)) => vec![t.as_str()],
        Some(serde_json::Value::Array(ts)) => ts.iter().filter_map(serde_json::Value::as_str).collect(),
        _ => vec![],
    }
}

/// `integer` or `number`, when that's what the argument is (an argument that also takes a string reads it itself).
fn numeric(schema: &serde_json::Value) -> Option<&'static str> {
    let types = schema_types(schema);
    if types.contains(&"string") {
        return None;
    }
    if types.contains(&"integer") {
        Some("integer")
    } else if types.contains(&"number") {
        Some("number")
    } else {
        None
    }
}

fn parse_number(s: &str, kind: &str) -> Option<serde_json::Value> {
    let s = s.trim();
    if kind == "integer" {
        s.parse::<i64>().ok().map(serde_json::Value::from)
    } else {
        s.parse::<f64>().ok().filter(|f| f.is_finite()).map(serde_json::Value::from)
    }
}

/// "get_snapshot takes: build (required; integer or string): The build number…" and an example call with the
/// required fields.
fn arguments_help(tool: &rmcp::model::Tool) -> String {
    let schema = &tool.input_schema;
    let required: Vec<&str> = schema
        .get("required")
        .and_then(|r| r.as_array())
        .map(|r| r.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let empty = serde_json::Map::new();
    let properties = schema.get("properties").and_then(|p| p.as_object()).unwrap_or(&empty);
    let mut lines = vec![format!("{} takes:", tool.name)];
    let mut example = serde_json::Map::new();
    let mut fields: Vec<(&String, &serde_json::Value)> = properties.iter().collect();
    // Required first, then by name (the JSON map keeps the schema's own order).
    fields.sort_by_key(|(name, _)| (!required.contains(&name.as_str()), name.as_str()));
    for (name, property) in fields {
        let kind = property_kind(property);
        let needed = required.contains(&name.as_str());
        let description = property
            .get("description")
            .and_then(|d| d.as_str())
            .map(|d| format!(": {}", d.split_whitespace().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        lines.push(format!("- {name} ({}{kind}){description}", if needed { "required; " } else { "" }));
        if needed {
            example.insert(name.clone(), example_value(name, &kind));
        }
    }
    if properties.is_empty() {
        lines.push("- no arguments".to_string());
    }
    lines.push(format!("Example: {}", serde_json::Value::Object(example)));
    lines.join("\n")
}

/// A property's JSON type in words: "string", "integer or string", "array", or "object" when the schema names a
/// definition.
fn property_kind(property: &serde_json::Value) -> String {
    let types: Vec<String> = match property.get("type") {
        Some(serde_json::Value::String(t)) => vec![t.clone()],
        Some(serde_json::Value::Array(ts)) => ts.iter().filter_map(|t| t.as_str()).map(str::to_string).collect(),
        _ => vec![],
    };
    let types: Vec<String> = types.into_iter().filter(|t| t != "null").collect();
    if types.is_empty() { "object".to_string() } else { types.join(" or ") }
}

fn example_value(name: &str, kind: &str) -> serde_json::Value {
    match kind.split(" or ").next().unwrap_or_default() {
        "integer" | "number" => json!(8),
        "boolean" => json!(true),
        "array" => json!([]),
        "string" => json!(format!("<{name}>")),
        _ => json!({}),
    }
}

type Service = StreamableHttpService<VisualCi, LocalSessionManager>;

/// The MCP endpoint as a service: stateless, so any web process can answer any request. It answers only for our own
/// hosts (DNS rebinding protection): the MCP host (`VISUALCI_MCP_URL`, where clients connect), the other configured
/// hosts, the app's address and localhost for development.
fn service() -> Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE
        .get_or_init(|| {
            StreamableHttpService::new(
                || Ok(VisualCi::new()),
                std::sync::Arc::new(LocalSessionManager::default()),
                StreamableHttpServerConfig::default()
                    .with_legacy_session_mode(false)
                    .with_json_response(true)
                    .with_allowed_hosts(allowed_hosts()),
            )
        })
        .clone()
}

/// The hosts the MCP endpoints answer for (DNS rebinding protection): the MCP host (`VISUALCI_MCP_URL`, where clients
/// connect), the other configured hosts, the app's address, `VISUALCI_MCP_HOSTS` and localhost for development.
fn allowed_hosts() -> Vec<String> {
    let mut hosts = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    let config = laravel::config();
    let configured = config.section::<crate::config::HostUrls>();
    let urls = [&configured.mcp, &configured.api, &configured.app, &configured.site]
        .into_iter()
        .flatten()
        .cloned()
        .chain([app_url(), config.app.url.clone()]);
    for url in urls {
        if let Some(host) = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)) {
            hosts.push(host);
        }
    }
    hosts.extend(config.section::<crate::config::Network>().mcp_hosts.iter().cloned());
    hosts.sort();
    hosts.dedup();
    hosts
}

/// `/mcp`, any method: who the request acts for goes into its extensions, with the Laravel context, and rmcp's
/// service answers it. A person's MCP client sends its OAuth access token (`vca_…`, for `<mcp url>/mcp` with the `mcp`
/// scope); the extractor finds personal and project tokens.
pub async fn handle(principal: Result<Principal, laravel::Error>, request: axum::extract::Request) -> Response {
    let began = Started(std::time::Instant::now());
    let principal = match principal {
        Ok(principal) => principal,
        Err(_) => match oauth_principal(bearer(&request).map(str::to_string)).await {
            Some(Ok(principal)) => principal,
            Some(Err(refusal)) => return refused(&refusal),
            None => {
                let sent = request.headers().contains_key(axum::http::header::AUTHORIZATION);
                return unauthorized(sent);
            }
        },
    };
    let mut request = request;
    request.extensions_mut().insert(principal);
    request.extensions_mut().insert(began);
    context::carry(&mut request);
    match service().oneshot(request).await {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    }
}

/// The bearer token of a request, if it sent one.
/// Each side's page count, `(base, head)` ([`crate::domain::pages::side_counts`]).
fn page_counts(pages: &[crate::domain::detail::PageDetail]) -> (usize, usize) {
    crate::domain::pages::side_counts(pages.iter().map(|p| (p.base_index, p.head_index)))
}

fn bearer(request: &axum::extract::Request) -> Option<&str> {
    oauth_provider::bearer(request.headers().get(axum::http::header::AUTHORIZATION).and_then(|v| v.to_str().ok()))
}

/// Whether a token is shaped like one of the OAuth server's access tokens (`vca_…`).
async fn is_access_token(token: &str) -> bool {
    match laravel::container::resolve::<oauth_provider_laravel::OAuth>().await {
        Ok(oauth) => oauth.provider().config().prefixes.kind(token) == oauth_provider::token::Kind::Access,
        Err(_) => false,
    }
}

/// The person an OAuth access token (a request's bearer token) acts for on `/mcp`: `None` when it isn't one, `Some(Err)` with
/// why a token was refused.
pub(crate) async fn oauth_principal(token: Option<String>) -> Option<Result<Principal, oauth_provider::Refusal>> {
    let token = token?;
    if !is_access_token(&token).await {
        return None;
    }
    match Principal::from_oauth(&token, &resource(), crate::auth::oauth::MCP_SCOPE).await {
        Ok(Ok((user, client_id))) => {
            Some(Ok(Principal::User { user: Box::new(user), via: crate::auth::Via::OAuth { client_id } }))
        }
        Ok(Err(refusal)) => Some(Err(refusal)),
        Err(e) => {
            tracing::error!(error = %e, "checking an MCP OAuth access token");
            Some(Err(oauth_provider::Refusal::Unavailable(e.to_string())))
        }
    }
}

/// An OAuth access token refused on `/mcp`: a 401 (or a 403 for a token without the `mcp` scope, a 503 when it
/// couldn't be checked) with the challenge, so the client can sign in again.
fn refused(refusal: &oauth_provider::Refusal) -> Response {
    use oauth_provider::Refusal;
    let challenge = oauth_provider::provider::challenge(&resource(), &[crate::auth::oauth::MCP_SCOPE.into()], refusal);
    let (status, message) = match refusal {
        Refusal::InsufficientScope { .. } => {
            (axum::http::StatusCode::FORBIDDEN, "This token doesn't have the mcp scope.".to_string())
        }
        Refusal::Unavailable(_) => {
            (axum::http::StatusCode::SERVICE_UNAVAILABLE, "The token couldn't be checked; try again.".to_string())
        }
        Refusal::Invalid(why) => (axum::http::StatusCode::UNAUTHORIZED, why.clone()),
        _ => (
            axum::http::StatusCode::UNAUTHORIZED,
            "The token is unknown, expired or revoked. Connect again.".to_string(),
        ),
    };
    (status, [(axum::http::header::WWW_AUTHENTICATE, challenge)], message).into_response()
}

/// No token (`sent` false), or one we don't know. The challenge names the protected resource's metadata (RFC 9728
/// section 5.1), which is how an MCP client finds the OAuth server to sign in with: the MCP spec requires it. As
/// today's server sent it: through oauth-provider's `challenge`, scope `mcp`, and `invalid_token` for a token we
/// don't know. (3 Dec 2026: app/ answered a bare `Bearer`, and clients couldn't find the sign-in.)
fn unauthorized(sent: bool) -> Response {
    use oauth_provider::Refusal;
    let refusal = if sent { Refusal::Invalid("The token is unknown or revoked.".into()) } else { Refusal::Missing };
    let message = if sent {
        "The token is unknown or revoked. Connect again, or send a live token.".to_string()
    } else {
        "Connect with OAuth (your MCP client opens VisualCI's sign-in), or send a personal (vcu_...) or project \
         (vci_...) token as Authorization: Bearer <token>."
            .to_string()
    };
    let challenge = oauth_provider::provider::challenge(&resource(), &["mcp".to_string()], &refusal);
    (axum::http::StatusCode::UNAUTHORIZED, [(axum::http::header::WWW_AUTHENTICATE, challenge)], message).into_response()
}

/// The MCP server as an OAuth protected resource, as its metadata names it: `<VISUALCI_MCP_URL>/mcp`, or on one host
/// (no host URLs) `<APP_URL>/mcp`.
fn resource() -> String {
    let config = laravel::config();
    let base = config
        .get::<crate::config::HostUrls>()
        .and_then(|h| h.mcp.clone())
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| config.app.url.clone());
    format!("{}/mcp", base.trim().trim_end_matches('/'))
}

#[cfg(test)]
mod deadline_tests {
    use super::*;

    fn run<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime").block_on(future)
    }

    /// A tool call that runs out of time answers with a tool error that names it, not a cut connection, and carries on
    /// to the end in the background instead of stopping halfway.
    #[test]
    fn a_tool_call_past_its_deadline_answers_with_a_tool_error_and_finishes() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static FINISHED: AtomicBool = AtomicBool::new(false);
        let slow = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            FINISHED.store(true, Ordering::SeqCst);
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "late": true }))))
        };
        let answer = run(async {
            let answer =
                within(&slots(4), std::time::Duration::from_millis(20), "download_build", PastDeadline::Finish, slow)
                    .await;
            assert!(!FINISHED.load(Ordering::SeqCst), "answered before the call finished");
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            answer
        })
        .expect("an answer");
        assert!(FINISHED.load(Ordering::SeqCst), "the call carried on past its deadline");
        let rmcp::model::CallToolResponse::Complete(result) = answer else { panic!("a complete answer") };
        assert_eq!(result.is_error, Some(true));
        let text = result.content[0].as_text().map(|t| t.text.clone()).unwrap_or_default();
        assert!(text.starts_with("download_build didn't finish within 25 seconds"), "{text}");
        assert!(text.contains("carries on in the background"), "{text}");
        let counted = |tool: &str| tool_timeouts().into_iter().find(|(t, _)| t == tool).map_or(0, |(_, n)| n);
        assert_eq!(counted("download_build"), 1, "counted for the metrics");

        let quick = async { Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "ok": true })))) };
        let answer = run(within(&slots(4), std::time::Duration::from_secs(1), "get_build", PastDeadline::Stop, quick))
            .expect("an answer");
        let rmcp::model::CallToolResponse::Complete(result) = answer else { panic!("a complete answer") };
        assert_ne!(result.is_error, Some(true));
        assert_eq!(counted("get_build"), 0, "a call in time isn't counted");
    }

    fn slots(n: usize) -> std::sync::Arc<tokio::sync::Semaphore> {
        std::sync::Arc::new(tokio::sync::Semaphore::new(n))
    }

    fn text(answer: Result<rmcp::model::CallToolResponse, ErrorData>) -> (Option<bool>, String) {
        let rmcp::model::CallToolResponse::Complete(result) = answer.expect("an answer") else {
            panic!("a complete answer")
        };
        (result.is_error, result.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()).unwrap_or_default())
    }

    /// A read-only call past its deadline is stopped, not left running: it frees its memory and its slot.
    #[test]
    fn a_read_only_call_past_its_deadline_is_stopped() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static FINISHED: AtomicBool = AtomicBool::new(false);
        let pool = slots(1);
        let slow = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            FINISHED.store(true, Ordering::SeqCst);
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "late": true }))))
        };
        let (error, message) = text(run(async {
            let answer =
                within(&pool, std::time::Duration::from_millis(20), "get_snapshot", PastDeadline::Stop, slow).await;
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            answer
        }));
        assert!(!FINISHED.load(Ordering::SeqCst), "the call was stopped");
        assert_eq!(error, Some(true));
        assert!(message.contains("so it was stopped"), "{message}");
        assert_eq!(pool.available_permits(), 1, "its slot is free again");
    }

    /// A stopped call's work on a blocking thread keeps the call's slot until it ends: stopping the task can't stop it.
    #[test]
    fn a_stopped_calls_blocking_work_keeps_its_slot_until_it_ends() {
        let pool = slots(1);
        let rt = tokio::runtime::Builder::new_multi_thread().enable_time().build().expect("a runtime");
        let (error, _) = text(rt.block_on(async {
            let call = async {
                let held = crate::held_slot::for_blocking();
                assert!(held.is_some(), "a tool call has a slot to hand on");
                tokio::task::spawn_blocking(move || {
                    let _held = held;
                    std::thread::sleep(std::time::Duration::from_millis(600));
                })
                .await
                .ok();
                Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "late": true }))))
            };
            within(&pool, std::time::Duration::from_millis(50), "get_snapshot", PastDeadline::Stop, call).await
        }));
        assert_eq!(error, Some(true), "stopped at its deadline");
        assert_eq!(pool.available_permits(), 0, "the blocking work still holds the slot");
        std::thread::sleep(std::time::Duration::from_millis(900));
        assert_eq!(pool.available_permits(), 1, "freed when the blocking work ended");
        assert!(crate::held_slot::for_blocking().is_none(), "no slot outside a tool call");
        rt.shutdown_background();
    }

    /// Read-only tools are stopped at the deadline; tools that write, unknown tools and download_build (which writes a
    /// row and queues a job) finish.
    #[test]
    fn which_calls_are_stopped_follows_the_tools_annotations() {
        let router = VisualCi::new().tool_router;
        let past = |name: &str| PastDeadline::of(router.get(name));
        for name in ["get_build", "get_snapshot", "contact_sheet", "list_builds", "whoami"] {
            assert_eq!(past(name), PastDeadline::Stop, "{name}");
        }
        for name in ["review", "upload_snapshots", "finalize_build", "download_build", "no_such_tool"] {
            assert_eq!(past(name), PastDeadline::Finish, "{name}");
        }
    }

    /// No more calls run at once than there are slots, however many arrive together: the rest wait for a slot, and a
    /// call that finds none within SLOT_WAIT is answered busy, without starting.
    #[test]
    fn calls_beyond_the_slots_wait_and_then_are_answered_busy() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        static STARTED: AtomicUsize = AtomicUsize::new(0);
        let pool = slots(2);
        let call = |hold: u64| async move {
            STARTED.fetch_add(1, Ordering::SeqCst);
            let now = RUNNING.fetch_add(1, Ordering::SeqCst) + 1;
            MOST.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(hold)).await;
            RUNNING.fetch_sub(1, Ordering::SeqCst);
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "ok": true }))))
        };
        let answers =
            tokio::runtime::Builder::new_multi_thread().enable_time().build().expect("a runtime").block_on(async {
                // Six short calls: two run at once, the others wait their turn and all finish.
                let short: Vec<_> = (0..6)
                    .map(|_| {
                        let pool = pool.clone();
                        tokio::spawn(async move {
                            within(&pool, std::time::Duration::from_secs(5), "get_build", PastDeadline::Stop, call(50))
                                .await
                        })
                    })
                    .collect();
                let mut answers = Vec::new();
                for t in short {
                    answers.push(t.await.expect("joined"));
                }
                answers
            });
        assert_eq!(MOST.load(Ordering::SeqCst), 2, "never more than two at once");
        assert!(answers.into_iter().all(|a| text(a).0 != Some(true)), "every call that got a slot answered");

        // A write call past its deadline carries on detached and keeps its slot until it really ends: with 8 slots, it
        // and 7 slow calls fill them, and a ninth call is answered busy, never starts, and is told how long to wait.
        STARTED.store(0, Ordering::SeqCst);
        let pool = slots(8);
        let rt = tokio::runtime::Builder::new_multi_thread().enable_time().build().expect("a runtime");
        let (error, message) = text(rt.block_on(async {
            let (late_error, late) = text(
                within(&pool, std::time::Duration::from_millis(10), "review", PastDeadline::Finish, call(6_000)).await,
            );
            assert_eq!(late_error, Some(true));
            assert!(late.contains("carries on in the background"), "{late}");
            assert_eq!(pool.available_permits(), 7, "the detached write still holds its slot");
            for _ in 0..7 {
                let pool = pool.clone();
                tokio::spawn(async move {
                    within(&pool, std::time::Duration::from_secs(10), "get_build", PastDeadline::Stop, call(6_000))
                        .await
                });
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            within(&pool, std::time::Duration::from_secs(10), "get_build", PastDeadline::Stop, call(0)).await
        }));
        assert_eq!(error, Some(true));
        assert!(message.starts_with("VisualCI is busy with other MCP calls"), "{message}");
        assert!(message.contains(&format!("Wait {BUSY_RETRY_SECS} seconds")), "{message}");
        assert_eq!(STARTED.load(Ordering::SeqCst), 8, "the ninth call never started");
        assert!(tool_busy().iter().any(|(t, n)| t == "get_build" && *n >= 1), "counted for the metrics");
        rt.shutdown_background();
    }

    /// The call runs in the caller's span, so what a tool logs carries the request's tags.
    #[test]
    fn a_tool_call_runs_in_the_requests_span() {
        let _guard = tracing::subscriber::set_default(tracing_subscriber::registry());
        let span = tracing::info_span!("request");
        let call = async {
            let name = tracing::Span::current().metadata().map(|m| m.name());
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "span": name }))))
        };
        let answer = run(tracing::Instrument::instrument(
            within(&slots(4), std::time::Duration::from_secs(1), "get_build", PastDeadline::Stop, call),
            span,
        ))
        .expect("an answer");
        let rmcp::model::CallToolResponse::Complete(result) = answer else { panic!("a complete answer") };
        assert_eq!(result.structured_content, Some(json!({ "span": "request" })));
    }

    /// The deadline counts from the request's start, so time spent receiving a large body comes out of it.
    #[test]
    fn the_deadline_counts_from_the_request_start() {
        let long_ago = std::time::Instant::now() - TOOL_DEADLINE;
        let quick = async {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "ok": true }))))
        };
        let answer = run(within_deadline("upload_snapshots", long_ago, Slots::Tools, PastDeadline::Finish, quick))
            .expect("an answer");
        let rmcp::model::CallToolResponse::Complete(result) = answer else { panic!("a complete answer") };
        assert_eq!(result.is_error, Some(true), "no time left after a 25 second upload");
    }

    /// A 40-page change isn't hidden: the pages left out are named, by default and past a long `pages` list.
    #[test]
    fn get_snapshot_names_the_pages_it_leaves_images_out_for() {
        let changed: Vec<i32> = (0..40).collect();
        let wanted: Vec<i32> = changed.iter().take(DEFAULT_IMAGE_PAGES).copied().collect();
        assert_eq!(images_left_out(None, &changed, &wanted), (3..40).collect::<Vec<_>>());
        let asked: Vec<i32> = (10..20).collect();
        assert_eq!(images_left_out(Some(&asked), &changed, &asked[..MAX_IMAGE_PAGES]), (16..20).collect::<Vec<_>>());
        assert!(images_left_out(Some(&[1, 2]), &changed, &[1, 2]).is_empty());
        // Repeats count once: seven positions with one repeated leave nothing out.
        assert!(images_left_out(Some(&[1, 1, 2, 3, 4, 5, 6]), &changed, &[1, 2, 3, 4, 5, 6]).is_empty());
        assert!(images_left_out(None, &[0, 1], &[0, 1]).is_empty());
    }

    /// Every wait stays inside the tool deadline, which stays inside the request's 30 seconds; a larger `wait` is
    /// clamped, and the answer says so.
    #[test]
    fn download_build_never_waits_past_the_request_limit() {
        assert!(MAX_WAIT < TOOL_DEADLINE && TOOL_DEADLINE < std::time::Duration::from_secs(30));
        let (wait, note) = download_wait(Some(60));
        assert_eq!(wait, MAX_WAIT);
        assert!(note.is_some_and(|n| n.contains("at most 20 seconds") && n.contains("not 60")));
        assert_eq!(download_wait(Some(5)), (std::time::Duration::from_secs(5), None));
        assert_eq!(download_wait(None), (std::time::Duration::from_secs(10), None));
    }
}
