use async_trait::async_trait;
use loco_rs::{
    Result,
    app::{AppContext, Hooks, Initializer},
    bgworker::{BackgroundWorker, Queue},
    boot::{BootResult, StartMode, create_app},
    config::Config,
    controller::AppRoutes,
    db::{self, truncate_table},
    environment::Environment,
    task::Tasks,
};
use migration::Migrator;
use std::path::Path;

use crate::{
    blobstore::BlobStore,
    controllers,
    models::_entities::users,
    settings::Settings,
    tasks,
    workers::{
        github_check::GithubCheckWorker, process_build::ProcessBuildWorker, summarize_build::SummarizeBuildWorker,
    },
};

pub struct App;
#[async_trait]
impl Hooks for App {
    fn app_name() -> &'static str {
        env!("CARGO_CRATE_NAME")
    }

    fn app_version() -> String {
        format!(
            "{} ({})",
            env!("CARGO_PKG_VERSION"),
            option_env!("BUILD_SHA").or(option_env!("GITHUB_SHA")).unwrap_or("dev")
        )
    }

    async fn boot(mode: StartMode, environment: &Environment, config: Config) -> Result<BootResult> {
        create_app::<Self, Migrator>(mode, environment, config).await
    }

    async fn after_context(ctx: AppContext) -> Result<AppContext> {
        let settings = Settings::from_context(&ctx)?;
        let store = BlobStore::new(&settings.storage)?;
        if ctx.environment != Environment::Production
            && let Err(e) = store.ensure_bucket().await
        {
            tracing::warn!(error = %e, "couldn't create the storage bucket");
        }
        ctx.shared_store.insert(store);
        Ok(ctx)
    }

    async fn after_routes(router: axum::Router, ctx: &AppContext) -> Result<axum::Router> {
        // The MCP server is outside Loco's routes: rmcp's service, behind a project-token check.
        let mcp = axum::Router::new()
            .nest_service("/mcp", crate::mcp::service(ctx))
            .layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::mcp::auth));
        let docs_home = axum::Router::new().route("/docs/", axum::routing::get(controllers::docs::docs_home));
        let hosts = Settings::from_context(ctx)?.hosts.as_ref().and_then(crate::hosts::Hosts::new);
        Ok(router
            .merge(mcp)
            .merge(docs_home)
            .layer(axum::middleware::from_fn(missing_files_are_not_found))
            .layer(axum::middleware::from_fn_with_state(hosts, crate::hosts::route_by_host)))
    }

    async fn initializers(_ctx: &AppContext) -> Result<Vec<Box<dyn Initializer>>> {
        Ok(vec![])
    }

    fn routes(_ctx: &AppContext) -> AppRoutes {
        AppRoutes::with_default_routes() // controller routes below
            .add_route(controllers::auth::routes())
            .add_route(controllers::api::routes())
            .add_route(controllers::renderer::routes())
            .add_route(controllers::session::routes())
            .add_route(controllers::ui::routes())
            .add_route(controllers::billing::routes())
            .add_route(controllers::status::routes())
            .add_route(controllers::docs::routes())
            .add_route(controllers::landing::routes())
    }
    async fn connect_workers(ctx: &AppContext, queue: &Queue) -> Result<()> {
        queue.register(ProcessBuildWorker::build(ctx)).await?;
        queue.register(GithubCheckWorker::build(ctx)).await?;
        queue.register(SummarizeBuildWorker::build(ctx)).await?;
        Ok(())
    }

    #[allow(unused_variables)]
    fn register_tasks(tasks: &mut Tasks) {
        // tasks-inject (do not remove)
        tasks.register(tasks::org_add_member::OrgAddMember);
        tasks.register(tasks::org_set_plan::OrgSetPlan);
        tasks.register(tasks::project_create::ProjectCreate);
        tasks.register(tasks::user_create::UserCreate);
        tasks.register(tasks::user_delete::UserDelete);
    }
    async fn truncate(ctx: &AppContext) -> Result<()> {
        truncate_table(&ctx.db, users::Entity).await?;
        Ok(())
    }
    async fn seed(ctx: &AppContext, base: &Path) -> Result<()> {
        db::seed::<users::ActiveModel>(&ctx.db, &base.join("users.yaml").display().to_string()).await?;
        Ok(())
    }
}

/// The static middleware answers any path it has no file for with the app's `index.html`, so client-side routes like
/// `/docspring/billing` load. For a path that names a file (`/favicon.ico`, `/logo.png`) that's wrong: crawlers take the
/// HTML for the file, and Cloudflare caches it by extension for hours. Those get a 404 instead.
async fn missing_files_are_not_found(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::{http::header, response::IntoResponse};
    let path = request.uri().path();
    // CLI downloads have no extension (/cli/visualci-aarch64-apple-darwin); install.sh must see a 404 for a missing one.
    let names_a_file = path.starts_with("/cli/")
        || path
            .rsplit('/')
            .next()
            .and_then(|last| last.rsplit_once('.'))
            .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && ext != "html");
    let response = next.run(request).await;
    let is_html = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    if names_a_file && is_html && response.status().is_success() {
        return (axum::http::StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-store")], "Not found\n")
            .into_response();
    }
    response
}
