//! `cargo loco task builds:expire`: fail every build that's been receiving with nothing new for an hour
//! (`builds::Model::expire_abandoned`) and conclude its check. Run every few minutes by a CronJob, which pushes its
//! result to a Gatus heartbeat (`VISUALCI_BUILDS_EXPIRE_HEARTBEAT_URL` and `_TOKEN`); `/status` reports the oldest
//! receiving build as `oldest_receiving_seconds`, which stays under the hour while this runs.

use loco_rs::prelude::*;

use crate::models::builds;

pub struct BuildsExpire;

#[async_trait]
impl Task for BuildsExpire {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "builds:expire".to_string(),
            detail: "Fail builds that stopped receiving an hour ago.\nUsage:\ncargo loco task builds:expire"
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let outcome = async {
            let ids = builds::Model::expire_abandoned(&ctx.db, None).await?;
            for id in &ids {
                crate::workers::build_changed(ctx, *id).await?;
            }
            Ok::<usize, Error>(ids.len())
        }
        .await;
        crate::heartbeat::push(
            "VISUALCI_BUILDS_EXPIRE_HEARTBEAT",
            outcome.as_ref().map(|_| ()).map_err(ToString::to_string),
        )
        .await;
        println!("builds:expire: {} abandoned builds failed", outcome?);
        Ok(())
    }
}
