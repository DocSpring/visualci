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
        heartbeat::push("VISUALCI_DEMO_HEARTBEAT", result.as_ref().map(|_| ()).map_err(ToString::to_string)).await;
        let builds = result?;
        console.line(format!("demo reset: {}/{} has {builds} builds", demo::ORG, demo::PROJECT));
        Ok(())
    }
}
