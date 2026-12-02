//! VisualCI's MCP server on Laravel Rust: rmcp's Streamable HTTP service behind a Laravel route.
//!
//! The route sits behind `RequireToken` and the `OAuthTokens` guard (oauth-provider-laravel). The handler puts the
//! signed-in user and the request's Laravel context into the HTTP request's extensions and hands the request to
//! rmcp's service. rmcp runs each tool on a task of its own, where Laravel's task-local context is gone, so tools run
//! their database work inside the context they were handed ([`in_app`]).

use std::sync::{Arc, OnceLock};

use axum::response::{IntoResponse, Response};
use laravel::auth::Authenticated;
use laravel::context::Context;
use oauth_provider_laravel::Grant;
use rmcp::{
    ErrorData, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ServerCapabilities, ServerConfig},
    service::{RequestContext, RoleServer},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use tower::ServiceExt;

use crate::models::{Build, BuildGroup, EffectiveSnapshot, Membership, Organization, Project, User};

/// Who the request acts for, as the handler found them.
#[derive(Clone)]
struct Caller {
    user: User,
    client_id: String,
}

type Service = StreamableHttpService<VisualCi, LocalSessionManager>;

fn service() -> Service {
    static SERVICE: OnceLock<Service> = OnceLock::new();
    SERVICE
        .get_or_init(|| {
            StreamableHttpService::new(
                || Ok(VisualCi::new()),
                Arc::new(LocalSessionManager::default()),
                StreamableHttpServerConfig::default()
                    .with_legacy_session_mode(false)
                    .with_json_response(true)
                    .with_allowed_hosts(vec!["localhost".to_string(), "127.0.0.1".to_string()]),
            )
        })
        .clone()
}

/// `/mcp`: any method (POST for messages; GET and DELETE answer as rmcp does).
pub async fn handle(Authenticated(user): Authenticated<User>, grant: Grant, request: axum::extract::Request) -> Response {
    let mut request = request;
    request.extensions_mut().insert(Caller { user, client_id: grant.client_id().to_string() });
    if let Some(context) = Context::current() {
        request.extensions_mut().insert(context);
    }
    match service().oneshot(request).await {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    }
}

/// Run `work` in the Laravel context of the HTTP request this MCP request came in on.
async fn in_app<T>(rc: &RequestContext<RoleServer>, work: impl Future<Output = T>) -> Result<T, ErrorData> {
    let context = parts(rc)?.extensions.get::<Context>().cloned().ok_or_else(|| internal("no Laravel context"))?;
    Ok(context.scope(work).await)
}

fn parts(rc: &RequestContext<RoleServer>) -> Result<&axum::http::request::Parts, ErrorData> {
    rc.extensions.get::<axum::http::request::Parts>().ok_or_else(|| internal("no HTTP request"))
}

fn caller(rc: &RequestContext<RoleServer>) -> Result<Caller, ErrorData> {
    parts(rc)?.extensions.get::<Caller>().cloned().ok_or_else(|| internal("no caller"))
}

fn internal(e: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(e.to_string(), None)
}

#[derive(Clone)]
pub struct VisualCi {
    tool_router: ToolRouter<Self>,
}

impl VisualCi {
    fn new() -> Self {
        Self { tool_router: Self::tool_router() }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetBuildArgs {
    /// `org/project`.
    pub project: String,
    /// The build's number.
    pub number: i32,
}

#[tool_router]
impl VisualCi {
    #[tool(description = "Who this connection acts for.")]
    async fn whoami(&self, rc: RequestContext<RoleServer>) -> Result<CallToolResult, ErrorData> {
        let c = caller(&rc)?;
        Ok(CallToolResult::structured(json!({ "name": c.user.name, "email": c.user.email, "client_id": c.client_id })))
    }

    #[tool(description = "A build: its state and every snapshot, its own and the groups it reads from earlier builds.")]
    async fn get_build(
        &self,
        Parameters(args): Parameters<GetBuildArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let c = caller(&rc)?;
        in_app(&rc, get_build(c.user, args)).await?
    }
}

async fn get_build(user: User, args: GetBuildArgs) -> Result<CallToolResult, ErrorData> {
    let Some((org_slug, project_slug)) = args.project.split_once('/') else {
        return Ok(CallToolResult::error(vec![rmcp::model::ContentBlock::text("project is org/project")]));
    };
    let not_found = || Ok(CallToolResult::error(vec![rmcp::model::ContentBlock::text("no such build")]));
    let Some(org) = Organization::query().filter(Organization::slug.eq(org_slug)).first().await.map_err(internal)?
    else {
        return not_found();
    };
    let member = Membership::query()
        .filter(Membership::organization_id.eq(org.id) & Membership::user_id.eq(user.id))
        .exists()
        .await
        .map_err(internal)?;
    if !member {
        return not_found();
    }
    let Some(project) = Project::query()
        .filter(Project::organization_id.eq(org.id) & Project::slug.eq(project_slug))
        .first()
        .await
        .map_err(internal)?
    else {
        return not_found();
    };
    let Some(build) = Build::query()
        .filter(Build::project_id.eq(project.id) & Build::number.eq(args.number))
        .first()
        .await
        .map_err(internal)?
    else {
        return not_found();
    };
    let snapshots = EffectiveSnapshot::query()
        .filter(EffectiveSnapshot::build_id.eq(build.id))
        .order_by(EffectiveSnapshot::name.asc())
        .get()
        .await
        .map_err(internal)?;
    let groups = BuildGroup::query().filter(BuildGroup::build_id.eq(build.id)).get().await.map_err(internal)?;
    let sourced = groups.iter().filter(|g| g.source_build_id.is_some()).count();
    Ok(CallToolResult::structured(json!({
        "project": format!("{}/{}", org.slug, project.slug),
        "number": build.number,
        "branch": build.branch,
        "commit": build.commit_sha,
        "parent_commits": build.parent_commits.len(),
        "state": build.state,
        "review_state": build.review_state,
        "groups": { "total": groups.len(), "read_from_earlier_builds": sourced },
        "snapshots": snapshots.iter().map(|s| json!({
            "id": s.pid, "name": s.name, "platform": s.platform, "state": s.state, "sourced": s.sourced,
        })).collect::<Vec<_>>(),
    })))
}

#[tool_handler]
impl ServerHandler for VisualCi {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.capabilities = ServerCapabilities::builder().enable_tools().build();
        info
    }
}
