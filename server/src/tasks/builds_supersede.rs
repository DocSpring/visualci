//! `cargo loco task builds:supersede [dry_run:true]`: supersede the pending builds that a later approved or rejected
//! build already covers (same project, build name and environment, on its history), as reviews do from now on
//! (sc-8529), and update their GitHub checks. For builds from before that, such as docspring/visualci's #14 to #34.

use loco_rs::prelude::*;

use crate::{
    models::{_entities::builds as entity, builds},
    workers::github_check::{GithubCheckWorker, GithubCheckWorkerArgs},
};

pub struct BuildsSupersede;

#[async_trait]
impl Task for BuildsSupersede {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "builds:supersede".to_string(),
            detail:
                "Supersede pending builds a later review already covers.\nUsage:\ncargo loco task builds:supersede \
                     [dry_run:true]"
                    .to_string(),
        }
    }

    async fn run(&self, ctx: &AppContext, vars: &task::Vars) -> Result<()> {
        let dry_run = vars.cli_arg("dry_run").is_ok_and(|v| v == "true");
        let txn = ctx.db.begin().await?;
        // Oldest first, so each pending build is marked by the first review that covered it.
        let reviewed = entity::Entity::find()
            .filter(entity::Column::ReviewState.is_in(["approved", "rejected"]))
            .order_by_asc(entity::Column::Id)
            .all(&txn)
            .await?;
        let mut superseded = Vec::new();
        for b in reviewed {
            let b: builds::Model = b;
            superseded.extend(b.supersede_older_in(&txn).await?);
        }
        if dry_run {
            txn.rollback().await?;
            println!("would supersede {} builds: {superseded:?}", superseded.len());
            return Ok(());
        }
        txn.commit().await?;
        for id in &superseded {
            GithubCheckWorker::perform_later(ctx, GithubCheckWorkerArgs { build_id: *id }).await?;
        }
        println!("superseded {} builds: {superseded:?}", superseded.len());
        Ok(())
    }
}
