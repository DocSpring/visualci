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
    workers::{forge_check::CheckWorker, process_build::ProcessBuildWorker},
};

/// The git commit this binary was built from (`BUILD_SHA`, set by CI's image build), or `dev`.
pub const COMMIT: &str = match option_env!("BUILD_SHA") {
    Some(sha) => sha,
    None => match option_env!("GITHUB_SHA") {
        Some(sha) => sha,
        None => "dev",
    },
};

pub struct App;
#[async_trait]
impl Hooks for App {
    fn app_name() -> &'static str {
        env!("CARGO_CRATE_NAME")
    }

    fn app_version() -> String {
        format!("{} ({COMMIT})", env!("CARGO_PKG_VERSION"))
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
        crate::oauth::install(&ctx)?;
        // Repository URLs on the configured GitLab instance (when it isn't gitlab.com) parse as GitLab projects.
        if let Some(gitlab) = &settings.gitlab {
            crate::forge::register_gitlab_instance(&gitlab.base_url);
        }
        Ok(ctx)
    }

    async fn after_routes(router: axum::Router, ctx: &AppContext) -> Result<axum::Router> {
        // The MCP server is outside Loco's routes: rmcp's service, behind a token check (OAuth, personal or project).
        // Staff-only admin tools at `/mcp/admin` (`mcp::admin`), behind their own check.
        let admin = axum::Router::new()
            .nest_service("/mcp/admin", crate::mcp::admin::service(ctx))
            .route_layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::mcp::admin::auth));
        let mcp = axum::Router::new()
            .nest_service("/mcp", crate::mcp::service(ctx))
            // `route_layer`: the token check guards `/mcp` only, not the router's fallback, so other paths aren't
            // answered with the MCP server's 401.
            .route_layer(axum::middleware::from_fn_with_state(ctx.clone(), crate::mcp::auth));
        let settings = Settings::from_context(ctx)?;
        let hosts = settings.hosts.as_ref().and_then(crate::hosts::Hosts::new);
        // Browsers fetch blobs from the public endpoint, else the endpoint itself (`BlobStore`).
        crate::security_headers::init(Some(
            settings.storage.public_endpoint.as_deref().unwrap_or(&settings.storage.endpoint),
        ));
        Ok(router
            .merge(admin)
            .merge(mcp)
            .merge(crate::oauth::routes(ctx)?)
            .layer(axum::middleware::from_fn(missing_files_are_not_found))
            .layer(axum::middleware::from_fn_with_state(hosts, crate::hosts::route_by_host))
            // Outermost, so every response gets them, static files and other hosts' 404s included.
            .layer(axum::middleware::from_fn(crate::security_headers::add)))
    }

    async fn initializers(_ctx: &AppContext) -> Result<Vec<Box<dyn Initializer>>> {
        Ok(vec![])
    }

    fn routes(_ctx: &AppContext) -> AppRoutes {
        AppRoutes::with_default_routes() // controller routes below
            .add_route(controllers::api::routes())
            .add_route(controllers::renderer::routes())
            .add_route(controllers::session::routes())
            .add_route(controllers::ui::routes())
            .add_route(controllers::billing::routes())
            .add_route(controllers::forge_webhooks::routes())
            .add_route(controllers::gallery::routes())
            .add_route(controllers::status::routes())
    }
    async fn connect_workers(ctx: &AppContext, queue: &Queue) -> Result<()> {
        queue.register(ProcessBuildWorker::build(ctx)).await?;
        queue.register(crate::workers::build_download::BuildDownloadWorker::build(ctx)).await?;
        queue.register(CheckWorker::build(ctx)).await?;
        queue.register(crate::workers::gallery_purge::GalleryPurgeWorker::build(ctx)).await?;
        queue.register(crate::workers::pr_comment::PrCommentWorker::build(ctx)).await?;
        queue.register(crate::workers::notify_feedback::NotifyFeedbackWorker::build(ctx)).await?;
        Ok(())
    }

    #[allow(unused_variables)]
    fn register_tasks(tasks: &mut Tasks) {
        // tasks-inject (do not remove)
        tasks.register(tasks::feedback_notify::FeedbackNotify);
        tasks.register(tasks::builds_expire::BuildsExpire);
        tasks.register(tasks::builds_supersede::BuildsSupersede);
        tasks.register(tasks::demo_reset::DemoReset);
        tasks.register(tasks::forge_sync::ForgeSync);
        tasks.register(tasks::org_add_member::OrgAddMember);
        tasks.register(tasks::org_delete::OrgDelete);
        tasks.register(tasks::org_set_plan::OrgSetPlan);
        tasks.register(tasks::project_create::ProjectCreate);
        tasks.register(tasks::project_prune_suite::ProjectPruneSuite);
        tasks.register(tasks::project_rename_suite::ProjectRenameSuite);
        tasks.register(tasks::retention_prune::RetentionPrune);
        tasks.register(tasks::screenshots_seed::ScreenshotsSeed);
        tasks.register(tasks::stripe_setup::StripeSetup);
        tasks.register(tasks::user_create::UserCreate);
        tasks.register(tasks::user_delete::UserDelete);
        tasks.register(tasks::user_set_staff::UserSetStaff);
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
    let names_a_file = path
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
