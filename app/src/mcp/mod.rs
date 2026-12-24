//! The MCP server at `/mcp` (Streamable HTTP, stateless), for coding agents. It does what the web app and the CI
//! API do except buy credits (a person decides what to spend): organizations, projects and their settings, project
//! tokens, builds, each snapshot's comparison (images, regions, text diffs), snapshot history, and reviews.
//!
//! Who a request acts for is an [`auth::Principal`](crate::auth::Principal): a person (an MCP client's OAuth token, or
//! a personal access token `vcu_...`) or a project token (`vci_...`, that one project).

pub mod admin;
pub mod args;
pub mod args_comments;
pub mod args_org;
pub mod args_sheet;
mod arguments;
mod client_name;
pub mod context;
mod counters;
mod deadline;
mod fit;
mod guesses;
mod image_rows;
pub mod images;
mod instructions;
mod legend;
mod listen;
pub mod schema;

pub(crate) use arguments::{coerce_strings, explain_arguments, unknown_arguments};
pub use counters::{record_tool_timeout, tool_busy, tool_timeouts};
pub use deadline::{BUSY_RETRY_SECS, MAX_WAIT, SLOT_WAIT, Started, TOOL_DEADLINE, started};
pub(crate) use deadline::{PastDeadline, Slots, within_deadline};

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
use self::args_comments::*;
use self::args_org::UpdateOrgArgs;
use self::args_sheet::ContactSheetArgs;
use self::instructions::INSTRUCTIONS;
use crate::auth::{Principal, Role};
use crate::domain::{self, build_settings::BuildSettings, builds::Invalid, comments, detail, snapshots as snaps};
use crate::http::api::builds::{BuildResponse, app_url, renderer_version};
use crate::models::{Build, Organization, Project, Snapshot};
use crate::storage::BlobStore;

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
/// image) or takes the renderer's fingerprint once it's drawn (a PDF). An Office document is known by its extension
/// and the ZIP signature, never opened here: the renderer converts it to a PDF.
fn classify(filename: Option<&str>, bytes: &[u8]) -> (&'static str, Option<String>, &'static str) {
    if bytes.starts_with(b"%PDF") {
        return ("document", None, "application/pdf");
    }
    if let Some(content_type) = filename.and_then(|f| visualci_core::office::content_type(f, bytes)) {
        return ("document", None, content_type);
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

#[cfg(test)]
#[path = "classify_tests.rs"]
mod classify_tests;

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
pub mod review_filter;
mod tool_dates;
mod tools_account;
mod tools_builds;
mod tools_config;
mod tools_recompare;
mod tools_reviews;
mod tools_snapshots;
mod tools_uploads;
mod tools_whoami;

impl VisualCi {
    #[must_use]
    pub fn new() -> Self {
        let mut tool_router = Self::account_tools()
            + Self::builds_tools()
            + Self::snapshots_tools()
            + Self::reviews_tools()
            + Self::recompare_tools()
            + Self::uploads_tools()
            + Self::config_tools()
            + Self::whoami_tools();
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
        Ok(Err(Role::refusal(role, needed, what)))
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
                let found = crate::http::api::project_by_slugs(org_slug, project_slug).await.map_err(internal)?;
                // A public project (the demo) can be read by anyone; writes still need a role (`need_role`).
                let visible = match &found {
                    Some(p) => p.public || principal.role_in(p).await.map_err(internal)?.is_some(),
                    None => false,
                };
                let taken = found.is_some();
                if let Some(p) = found.filter(|_| visible) {
                    return Ok(Ok(p));
                }
                // Named as the forge names its repository, or not at all: what was likely meant (sc-12744)
                match guesses::resolve(&principal, arg, taken).await.map_err(internal)? {
                    Ok(id) => Ok(Ok(Project::find_or_fail(id).await.map_err(internal)?)),
                    Err(message) => Ok(Err(message)),
                }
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
        let peer = rc.peer.peer_info().and_then(|i| client_name::agent(&i.client_info));
        let agent = header.or(peer).filter(|a| !a.is_empty());
        match principal_of(rc) {
            Some(Principal::User {
                via: crate::auth::Via::OAuth { client_id } | crate::auth::Via::Admin { client_id },
                ..
            }) => {
                let client = parts.and_then(|p| p.extensions.get::<client_name::ClientName>()).map(|c| c.0.clone());
                domain::reviews::Via {
                    source: "oauth",
                    client: client.or(Some(client_id)),
                    agent,
                    token: None,
                    named: false,
                }
            }
            Some(Principal::User { via: crate::auth::Via::Token { name, .. }, .. }) => {
                domain::reviews::Via { source: "personal_token", client: None, agent, token: Some(name), named: false }
            }
            Some(Principal::Project { token_name, .. }) => domain::reviews::Via {
                source: "project_token",
                client: None,
                agent,
                token: Some(token_name),
                named: false,
            },
            _ => domain::reviews::Via { source: "personal_token", client: None, agent, token: None, named: false },
        }
    }

    /// Who's commenting: an agent (an MCP call), acting for its person or project token.
    fn author(rc: &RequestContext<RoleServer>) -> comments::Author {
        let via = Self::via(rc);
        comments::Author { user_id: user_id(rc), by_agent: true, agent: via.agent.or(via.client) }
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
        let setup = crate::auth::setup::for_agents(org.id, user_pid).await.map_err(internal)?;
        let admin = role == "admin";
        let members = if only.is_some() {
            Vec::new()
        } else {
            crate::auth::invitations::members_json(org.id, admin).await.map_err(internal)?
        };
        let pending =
            if admin { crate::auth::invitations::pending(org.id).await.map_err(internal)? } else { Vec::new() };
        let mut answer = json!({
            "slug": org.slug, "name": org.name, "role": role, "usage": usage, "members": members,
            "invitations": pending, "billing_url": format!("{}/{}/billing", app_url(), org.slug), "projects": list,
            "usage_history": history, "setup": setup,
            // What a new project starts with: a threshold, or (null) the defaults for each snapshot's kind
            "project_defaults": {
                "threshold": org.project_threshold, "default_diff_options": org.project_threshold.is_none(),
                "comment_when_unchanged": org.project_comment_when_unchanged,
            },
            "billing_email": if admin { org.billing_email.clone() } else { None },
        });
        fit::organization(&mut answer);
        Ok(answer)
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
                let name = parts.and_then(|p| p.extensions.get::<client_name::ClientName>()).map(|c| c.0.clone());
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
            (stats.pending, "comparing"),
        ];
        let mut parts: Vec<String> =
            counts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
        // A build that waits only on its settings says so, never "unchanged" (docspring/fleetlayer #2212, 9 Dec 2026).
        if stats.config > 0 {
            parts.push("visualci.yml changed".to_string());
        }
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
            "result": domain::builds::result(b),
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
        // Where it stands in one word: `approved` once approved, while `conclusion` keeps what the comparison found
        v["result"] = json!(domain::builds::result(build));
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
        // `pending`: changes still waiting for a review, as `review: "pending"` lists them. The stored count of that
        // name is snapshots not compared yet, read as "nothing to review" (build 6757): it's `comparing` here.
        v["stats"]["comparing"] = v["stats"]["pending"].take();
        v["stats"]["pending"] = json!(snaps::unreviewed(build).await.map_err(internal)?);
        // A large suite's groups (sc-8868): which matched their baselines' files; never `groups`, a paged rollup.
        if let Some(g) = domain::groups::summary(build).await.map_err(internal)? {
            v["suite_groups"] = json!({ "whole_suite_same_files": g["manifest_matched"], "same_files_as_base":
                g["unchanged_group_keys"], "files_changed": g["changed_groups"], "snapshots_carried":
                g["unchanged_snapshots"], "base_build": g["same_as_build"] });
        }
        // Rejected: how to clear it (push a fix, or re-capture a flaky change), and where a carried rejection came from
        if let Some(hint) = domain::rejections::of_build(build).await.map_err(internal)? {
            v["rejected"] = hint.json();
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
            .collect();
        let gone = domain::waiting::replaced(&pending).await.map_err(internal)?;
        let pending: Vec<Build> = pending.into_iter().filter(|b| !gone.contains(&b.id)).take(10).collect();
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

#[tool_handler(router = self.tool_router)]
impl ServerHandler for VisualCi {
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        rc: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let tool = self.tool_router.get(&request.name).cloned();
        let mut request = request;
        let notes = tool.as_ref().map(|t| guesses::rename(t, request.arguments.as_mut())).unwrap_or_default();
        if let Some(refused) = tool.as_ref().and_then(|t| unknown_arguments(t, request.arguments.as_ref())) {
            return Ok(refused);
        }
        if let Some(t) = &tool {
            coerce_strings(t, request.arguments.as_mut());
        }
        // rmcp runs the tool on a task of its own: run it in the HTTP request's Laravel context.
        let in_app = context::of(&rc);
        // Only a tool that exists names itself in the timeout counter.
        let name = tool.as_ref().map_or_else(|| "unknown".to_string(), |t| t.name.to_string());
        let started = started(&rc);
        let past = PastDeadline::of(tool.as_ref());
        let this = self.clone();
        let found = guesses::Notes::default();
        let noted = found.clone();
        let call = async move {
            let context = rmcp::handler::server::tool::ToolCallContext::new(&this, request, rc);
            guesses::noting(noted, this.tool_router.call(context)).await
        };
        let result = match in_app {
            Some(c) => within_deadline(&name, started, Slots::Tools, past, c.scope(call)).await,
            None => Err(internal("no Laravel context for this MCP request")),
        };
        let notes = [notes, found.lock().map(|n| n.clone()).unwrap_or_default()].concat();
        guesses::with_notes(&notes, explain_arguments(tool.as_ref(), result))
    }

    fn get_info(&self) -> ServerConfig {
        // listChanged: a listening client hears when a deploy changed the tools (`listen`)
        let mut capabilities = ServerCapabilities::builder().enable_tools().enable_tool_list_changed().build();
        // Standard Support (standardsupport.dev): level 1, feedback only.
        let mut support = serde_json::Map::new();
        support.insert("level".into(), json!(1));
        capabilities.extensions = Some([("dev.standardsupport/support".to_string(), support)].into_iter().collect());
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("visualci", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    fn accepted_subscription_filter(
        &self,
        _requested: &rmcp::model::SubscriptionFilter,
    ) -> Option<rmcp::model::SubscriptionFilter> {
        Some(listen::accepted())
    }

    async fn listen(&self, context: rmcp::service::SubscriptionContext) -> Result<(), ErrorData> {
        listen::run(context).await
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
    if let Principal::User { via: crate::auth::Via::OAuth { client_id }, .. } = &principal {
        client_name::name_into(client_id, &mut request).await;
    }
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
