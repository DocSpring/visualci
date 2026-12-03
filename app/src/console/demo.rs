//! `demo:reset`, daily: rebuild the public demo, visualci/demo, from scratch (`domain::demo`), undoing anything done to
//! it since. Pushes its result to `VISUALCI_DEMO_HEARTBEAT_URL` (and `_TOKEN`): Gatus alerts on a failed run and on a
//! day with no run.

use laravel::console::{Console, clap, command};

use super::heartbeat;
use crate::domain::demo;
use crate::storage::BlobStore;

#[derive(clap::Parser)]
#[command(name = "demo:reset")]
pub struct DemoReset;

#[command]
impl DemoReset {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let result = async {
            let store = BlobStore::current().await?;
            Box::pin(demo::reset(&store, &crate::http::api::builds::renderer_version())).await
        }
        .await;
        heartbeat::push(heartbeat::Heartbeat::Demo, result.as_ref().map(|_| ()).map_err(ToString::to_string)).await;
        let builds = result?;
        console.line(format!("demo reset: {}/{} has {builds} builds", demo::ORG, demo::PROJECT));
        Ok(())
    }
}

/// `screenshots:seed`: fill an empty database with the fixed dataset VisualCI's own screenshots are taken against
/// (`scripts/screenshots`, the CI's visual job). Run after `migrate:fresh`; sign in as `ada@example.com`.
#[derive(clap::Parser)]
#[command(name = "screenshots:seed")]
pub struct ScreenshotsSeed;

#[command]
impl ScreenshotsSeed {
    async fn handle(self, console: &mut Console) -> laravel::Result<()> {
        let store = BlobStore::current().await?;
        Box::pin(demo::screenshots_seed(&store, &crate::http::api::builds::renderer_version())).await?;
        console.line(format!("seeded; sign in as {}", demo::SCREENSHOTS_EMAIL));
        Ok(())
    }
}
