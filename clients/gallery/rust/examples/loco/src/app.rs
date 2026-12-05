use async_trait::async_trait;
use loco_rs::app::{AppContext, Hooks};
use loco_rs::bgworker::Queue;
use loco_rs::boot::{BootResult, StartMode, create_app};
use loco_rs::config::Config;
use loco_rs::controller::AppRoutes;
use loco_rs::environment::Environment;
use loco_rs::task::Tasks;
// region: uses
use std::sync::Arc;
use std::time::Duration;

use loco_rs::{Error, Result};
use serde::Deserialize;
use visualci_gallery::{Gallery, Options};
// endregion: uses

use crate::controllers;

pub struct App;

// region: settings
/// config/*.yaml's `settings:`.
#[derive(Deserialize)]
struct Settings {
    gallery_manifest: String,
}
// endregion: settings

#[async_trait]
impl Hooks for App {
    fn app_name() -> &'static str {
        env!("CARGO_CRATE_NAME")
    }

    async fn boot(mode: StartMode, environment: &Environment, config: Config) -> Result<BootResult> {
        create_app::<Self>(mode, environment, config).await
    }

    // region: routes
    fn routes(_ctx: &AppContext) -> AppRoutes {
        AppRoutes::with_default_routes().add_route(controllers::screenshots::routes())
    }
    // endregion: routes

    // region: after_context
    /// The gallery, read once at boot and kept in the shared store. When the manifest can't be read, the app doesn't
    /// start, so a deploy fails and the running version keeps serving.
    async fn after_context(ctx: AppContext) -> Result<AppContext> {
        let settings: Settings = ctx.config.settings()?;
        let gallery = tokio::task::spawn_blocking(move || {
            let manifest = visualci_gallery::fetch(&settings.gallery_manifest, Duration::from_secs(20), 3)?;
            Gallery::new(&manifest, &Options::default().heading_level(1))
        })
        .await
        .map_err(Error::wrap)?
        .map_err(Error::wrap)?;
        ctx.shared_store.insert(Arc::new(gallery));
        Ok(ctx)
    }
    // endregion: after_context

    async fn connect_workers(_ctx: &AppContext, _queue: &Queue) -> Result<()> {
        Ok(())
    }

    fn register_tasks(_tasks: &mut Tasks) {}
}
