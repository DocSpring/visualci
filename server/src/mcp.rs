//! The MCP server at `/mcp` (Streamable HTTP, stateless), for coding agents: list a project's builds, see which
//! snapshots changed, look at each changed page (base, head and diff images, the diff's numbers and regions, the text
//! diff), and approve or reject. Authenticated with a project token, like the CI API: `Authorization: Bearer vci_...`.

use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use base64::Engine;
use loco_rs::{
    bgworker::BackgroundWorker,
    prelude::{AppContext, ColumnTrait, EntityTrait, QueryFilter},
};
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
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::{
    blobstore::BlobStore,
    controllers::api::BuildResponse,
    models::{_entities::organizations, builds, project_tokens, projects, snapshots},
    settings::Settings,
};

const INSTRUCTIONS: &str = "VisualCI compares the PDFs, screenshots and images a test suite produces with approved \
baselines, page by page. Use it after a CI run or a local `visualci check` to see what changed visually: \
`list_builds`, then `get_build` for the changed snapshots, then `get_snapshot` to look at a changed snapshot's pages \
(base, head and diff images, the changed regions, and the page's text diff). Fix the code when a change is a \
regression. Approve with `review` only when the person you work for asked for the change.";

/// At most this many pages' images go into one `get_snapshot` answer, unless pages are named.
const DEFAULT_IMAGE_PAGES: usize = 3;

#[derive(Clone)]
pub struct VisualCi {
    ctx: AppContext,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListBuildsArgs {
    /// Only builds of this branch.
    pub branch: Option<String>,
    /// How many, newest first (default 20, at most 100).
    pub limit: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BuildArgs {
    /// The build number (as in the build's URL) or its id.
    pub build: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SnapshotArgs {
    /// The build number or id.
    pub build: String,
    /// The snapshot's name, as `get_build` lists it.
    pub name: String,
    /// The snapshot's platform, when it has one.
    #[serde(default)]
    pub platform: String,
    /// Positions of the pages to include images for (from a previous answer). Default: the first three changed pages.
    pub pages: Option<Vec<i32>>,
    /// Which images to include: `all` (base, head, diff; the default), `diff`, `head`, or `none`.
    pub images: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReviewArgs {
    pub build: String,
    /// `approve` or `reject`.
    pub action: String,
    /// Snapshot names to review; all changed snapshots when left out.
    pub snapshots: Option<Vec<String>>,
}

fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![Content::text(message.into())])
}

fn internal(e: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(e.to_string(), None)
}

/// The project the request's token belongs to (`auth` put it in the HTTP request's extensions).
fn project_of(rc: &RequestContext<RoleServer>) -> Option<projects::Model> {
    rc.extensions.get::<axum::http::request::Parts>().and_then(|p| p.extensions.get::<projects::Model>().cloned())
}

impl VisualCi {
    pub fn new(ctx: AppContext) -> Self {
        Self { ctx, tool_router: Self::tool_router() }
    }

    async fn find_build(&self, project: &projects::Model, build: &str) -> Option<builds::Model> {
        let db = &self.ctx.db;
        if let Ok(number) = build.trim_start_matches('#').parse::<i32>() {
            return builds::Model::find_by_number(db, project.id, number).await.ok();
        }
        let pid = uuid::Uuid::parse_str(build).ok()?;
        builds::Model::find_by_pid(db, pid).await.ok().filter(|b| b.project_id == project.id)
    }

    async fn build_json(
        &self,
        project: &projects::Model,
        build: &builds::Model,
    ) -> Result<serde_json::Value, ErrorData> {
        let settings = Settings::from_context(&self.ctx).map_err(internal)?;
        let org = organizations::Entity::find_by_id(project.organization_id)
            .one(&self.ctx.db)
            .await
            .map_err(internal)?
            .map(|o| o.slug)
            .unwrap_or_default();
        let mut v = serde_json::to_value(BuildResponse::new(build, project, &org, &settings)).map_err(internal)?;
        v["branch"] = json!(build.branch);
        v["commit"] = json!(build.commit_sha);
        v["pr_number"] = json!(build.pr_number);
        v["mode"] = json!(build.mode);
        v["created_at"] = json!(build.created_at.to_rfc3339());
        Ok(v)
    }
}

#[tool_router]
impl VisualCi {
    #[tool(
        description = "List the project's builds, newest first: number, branch, commit, state, conclusion (unchanged, changes or failed), review state and counts.",
        annotations(title = "List builds", read_only_hint = true, open_world_hint = false)
    )]
    async fn list_builds(
        &self,
        Parameters(args): Parameters<ListBuildsArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(project) = project_of(&rc) else { return Ok(tool_error("missing project token")) };
        let limit = args.limit.unwrap_or(20).clamp(1, 100);
        let mut list = Vec::new();
        for b in builds::Model::recent(&self.ctx.db, project.id, 500).await.map_err(internal)? {
            if args.branch.as_ref().is_some_and(|br| *br != b.branch) {
                continue;
            }
            list.push(self.build_json(&project, &b).await?);
            if list.len() as u64 >= limit {
                break;
            }
        }
        Ok(CallToolResult::structured(json!({ "builds": list })))
    }

    #[tool(
        description = "A build's status and its snapshots that need attention (changed, added, removed, failed), with how many pages changed in each. Unchanged snapshots are only counted.",
        annotations(title = "Get build", read_only_hint = true, open_world_hint = false)
    )]
    async fn get_build(
        &self,
        Parameters(args): Parameters<BuildArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(project) = project_of(&rc) else { return Ok(tool_error("missing project token")) };
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let store = BlobStore::from_context(&self.ctx).map_err(internal)?;
        let mut items = Vec::new();
        for s in snapshots::Model::for_build(&self.ctx.db, build.id).await.map_err(internal)? {
            if !(s.is_change() || s.state == "failed") {
                continue;
            }
            let (pages, moved) = s.review_detail(&self.ctx.db, &store).await.map_err(internal)?;
            items.push(json!({
                "name": s.name, "platform": s.platform, "kind": s.kind, "state": s.state, "review": s.review,
                "error": s.error,
                "pages": pages.len(),
                "changed_pages": pages.iter().filter(|p| p.state == "changed").count(),
                "moved_lines": moved.len(),
            }));
        }
        let mut out = self.build_json(&project, &build).await?;
        out["snapshots"] = json!(items);
        Ok(CallToolResult::structured(out))
    }

    #[tool(
        description = "Look at one snapshot's comparison: for every page its operation (unchanged, changed, inserted, removed), the diff's changed pixels and regions, and the text diff; lines that moved to another page; and the base, head and diff images of changed pages (the first three, or the pages you name).",
        annotations(title = "Get snapshot", read_only_hint = true, open_world_hint = false)
    )]
    async fn get_snapshot(
        &self,
        Parameters(args): Parameters<SnapshotArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(project) = project_of(&rc) else { return Ok(tool_error("missing project token")) };
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let snapshot = snapshots::Entity::find()
            .filter(snapshots::snapshots::Column::BuildId.eq(build.id))
            .filter(snapshots::snapshots::Column::Name.eq(&args.name))
            .filter(snapshots::snapshots::Column::Platform.eq(&args.platform))
            .one(&self.ctx.db)
            .await
            .map_err(internal)?;
        let Some(snapshot) = snapshot else {
            return Ok(tool_error(format!("no snapshot {:?} in build {}", args.name, build.number)));
        };
        let store = BlobStore::from_context(&self.ctx).map_err(internal)?;
        let (pages, moved) = snapshot.review_detail(&self.ctx.db, &store).await.map_err(internal)?;

        let wanted: Vec<i32> = match &args.pages {
            Some(p) => p.clone(),
            None => {
                pages.iter().filter(|p| p.state == "changed").take(DEFAULT_IMAGE_PAGES).map(|p| p.position).collect()
            }
        };
        let which = args.images.as_deref().unwrap_or("all");
        let summary: Vec<serde_json::Value> = pages
            .iter()
            .map(|p| {
                json!({
                    "position": p.position,
                    "page": p.head_index.or(p.base_index).map(|i| i + 1),
                    "op": p.op, "state": p.state,
                    "changed_pixels": p.diff.as_ref().map(|d| d.changed_pixels),
                    "changed_fraction": p.diff.as_ref().map(|d| d.changed_fraction),
                    "regions": p.diff.as_ref().map(|d| &d.regions),
                    "text_diff": p.text_diff.iter().map(|l| format!("{}{}", l.tag, l.text)).collect::<Vec<_>>(),
                    "images_included": wanted.contains(&p.position) && which != "none",
                })
            })
            .collect();
        let header = json!({
            "name": snapshot.name, "platform": snapshot.platform, "kind": snapshot.kind, "state": snapshot.state,
            "review": snapshot.review, "error": snapshot.error, "build": build.number,
            "pages": summary,
            "moved_lines": moved.iter().map(|m| json!({ "text": m.text, "from_page": m.from_page + 1, "to_page": m.to_page + 1 })).collect::<Vec<_>>(),
        });

        let mut content = vec![Content::text(serde_json::to_string_pretty(&header).map_err(internal)?)];
        if which != "none" {
            let b64 = base64::engine::general_purpose::STANDARD;
            for p in pages.iter().filter(|p| wanted.contains(&p.position)) {
                let label = p.head_index.or(p.base_index).map_or(String::new(), |i| format!("page {}", i + 1));
                let images: Vec<(&str, &Option<String>)> = match which {
                    "diff" => vec![("diff", &p.overlay_image)],
                    "head" => vec![("head", &p.head_image)],
                    _ => vec![("base", &p.base_image), ("head", &p.head_image), ("diff", &p.overlay_image)],
                };
                for (kind, sha) in images {
                    let Some(sha) = sha else { continue };
                    let bytes = store.get(sha).await.map_err(internal)?;
                    content.push(Content::text(format!("{label} ({}), {kind}:", p.op)));
                    content.push(Content::image(b64.encode(bytes), "image/png"));
                }
            }
        }
        Ok(CallToolResult::success(content))
    }

    #[tool(
        description = "Approve or reject a build's changes, or some snapshots' changes. Approved snapshots become the baseline. Approve only changes the person you work for asked for.",
        annotations(title = "Review build", read_only_hint = false, destructive_hint = false, open_world_hint = false)
    )]
    async fn review(
        &self,
        Parameters(args): Parameters<ReviewArgs>,
        rc: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let Some(project) = project_of(&rc) else { return Ok(tool_error("missing project token")) };
        let Some(build) = self.find_build(&project, &args.build).await else {
            return Ok(tool_error(format!("no build {} in this project", args.build)));
        };
        let ids = match &args.snapshots {
            Some(names) => Some(
                snapshots::Model::for_build(&self.ctx.db, build.id)
                    .await
                    .map_err(internal)?
                    .into_iter()
                    .filter(|s| names.contains(&s.name))
                    .map(|s| s.id)
                    .collect(),
            ),
            None => None,
        };
        // Reviews by a project token are recorded without a user.
        match build.review(&self.ctx.db, None, &args.action, ids).await {
            Ok(build) => {
                crate::workers::github_check::GithubCheckWorker::perform_later(
                    &self.ctx,
                    crate::workers::github_check::GithubCheckWorkerArgs { build_id: build.id },
                )
                .await
                .map_err(internal)?;
                Ok(CallToolResult::structured(self.build_json(&project, &build).await?))
            }
            Err(e) => Ok(tool_error(e.to_string())),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for VisualCi {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("visualci", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

/// The MCP endpoint as an axum service: stateless, so any web process can answer any request.
/// It answers only for our own hosts (DNS rebinding protection): the public URL's host, and localhost for development.
pub fn service(ctx: &AppContext) -> StreamableHttpService<VisualCi, LocalSessionManager> {
    let mut hosts = vec!["localhost".to_string(), "127.0.0.1".to_string()];
    if let Some(host) = Settings::from_context(ctx)
        .ok()
        .and_then(|s| url::Url::parse(&s.public_url).ok())
        .and_then(|u| u.host_str().map(str::to_string))
    {
        hosts.push(host);
    }
    hosts.sort();
    hosts.dedup();
    let ctx = ctx.clone();
    StreamableHttpService::new(
        move || Ok(VisualCi::new(ctx.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true)
            .with_allowed_hosts(hosts),
    )
}

/// Every MCP request needs a project token; the project goes into the request's extensions for the tools.
pub async fn auth(State(ctx): State<AppContext>, mut request: Request, next: Next) -> Response {
    let token = request
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or_default()
        .to_string();
    match project_tokens::Model::authenticate(&ctx.db, &token).await {
        Ok(project) => {
            request.extensions_mut().insert(project);
            next.run(request).await
        }
        Err(_) => (
            StatusCode::UNAUTHORIZED,
            [(axum::http::header::WWW_AUTHENTICATE, "Bearer")],
            "a VisualCI project token is required: Authorization: Bearer vci_...",
        )
            .into_response(),
    }
}
