//! `cargo loco task builds:expire`: fail every CI build that's been receiving with nothing new for an hour, and finish
//! every such local build as a subset (`workers::expire_abandoned`), and conclude their checks. Run every few minutes by a CronJob, which pushes its
//! result to a Gatus heartbeat (`VISUALCI_BUILDS_EXPIRE_HEARTBEAT_URL` and `_TOKEN`); `/status` reports the oldest
//! receiving build as `oldest_receiving_seconds`, which stays under the hour while this runs.

use loco_rs::prelude::*;

pub struct BuildsExpire;

#[async_trait]
impl Task for BuildsExpire {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "builds:expire".to_string(),
            detail: "Fail builds that stopped receiving an hour ago, and send queued emails.\nUsage:\ncargo loco task builds:expire"
                .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, _vars: &task::Vars) -> Result<()> {
        let outcome = async {
            let expired = crate::workers::expire_abandoned(ctx, None).await?;
            // Local builds nobody looked at for a week leave the waiting lists.
            let idle = crate::models::builds::Model::close_idle_local(&ctx.db).await?;
            if !idle.is_empty() {
                println!("builds:expire: {} idle local builds closed", idle.len());
            }
            // Emails that weren't sent at once (Postmark down, or queued where nothing could send them): the
            // ten-minute sweep sends them.
            let emails = crate::notify::deliver_pending(ctx).await?;
            println!("builds:expire: {emails} queued emails sent");
            Ok::<usize, Error>(expired)
        }
        .await;
        crate::heartbeat::push(
            "VISUALCI_BUILDS_EXPIRE_HEARTBEAT",
            outcome.as_ref().map(|_| ()).map_err(ToString::to_string),
        )
        .await;
        println!("builds:expire: {} abandoned builds failed or finished", outcome?);
        Ok(())
    }
}
