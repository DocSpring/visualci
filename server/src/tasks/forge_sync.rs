//! `cargo loco task forge:sync`: recheck every forge-derived membership through the forge app's installations, so
//! access lost without a webhook goes within the hour (an hourly CronJob). People the forge can't answer for are left
//! as they were: their `synced_at` ages, which `/status` reports as `oldest_forge_sync_seconds`, and the run's
//! heartbeat (`VISUALCI_FORGE_SYNC_HEARTBEAT_URL` and `_TOKEN`, a Gatus external endpoint) reports a failure. The task
//! itself fails only when the sync can't run at all (the database), since a failed CronJob holds up deploys.

use loco_rs::prelude::*;

use crate::{access, forge::Forge, settings::Settings};

pub struct ForgeSync;

#[async_trait]
impl Task for ForgeSync {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "forge:sync".to_string(),
            detail: "Recheck everyone's forge-derived access.\nUsage:\ncargo loco task forge:sync".to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let settings = Settings::from_context(ctx)?;
        let mut failed_total = 0;
        for forge in Forge::all(&settings) {
            let (people, changed, failed) = match access::sync_all(&ctx.db, &forge).await {
                Ok(r) => r,
                Err(e) => {
                    crate::heartbeat::push("VISUALCI_FORGE_SYNC_HEARTBEAT", Err(e.to_string())).await;
                    return Err(e);
                }
            };
            println!(
                "{}: {people} people checked, {changed} memberships changed, {failed} failed",
                forge.kind().as_str()
            );
            failed_total += failed;
        }
        let outcome = if failed_total == 0 {
            Ok(())
        } else {
            Err(format!("{failed_total} people couldn't be checked; see the task's log"))
        };
        crate::heartbeat::push("VISUALCI_FORGE_SYNC_HEARTBEAT", outcome).await;
        Ok(())
    }
}
