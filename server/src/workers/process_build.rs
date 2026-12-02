//! Processes a finalized build: confirms uploads, queues renders, and once they're done compares and concludes.
//! Enqueued when a build's last shard finalizes and again whenever a render it waits on finishes.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    blobstore::BlobStore,
    models::{builds, projects},
    settings::Settings,
};

pub struct ProcessBuildWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct ProcessBuildWorkerArgs {
    pub build_id: i64,
}

#[async_trait]
impl BackgroundWorker<ProcessBuildWorkerArgs> for ProcessBuildWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: ProcessBuildWorkerArgs) -> Result<()> {
        let db = &self.ctx.db;
        let settings = Settings::from_context(&self.ctx)?;
        let store = BlobStore::from_context(&self.ctx)?;
        // One worker at a time per build; the second one in sees it done (or picks up where the first stopped).
        let lock = builds::Model::lock(db, args.build_id).await?;
        let build = builds::Model::find_by_id(db, args.build_id).await?;
        let project = projects::Model::find_by_id(db, build.project_id).await?;
        let build_id = build.id;
        // Out of credits part-way (a large build's pages): stop here rather than draw the rest.
        let build = build.charge_or_stop(&self.ctx).await?;
        if build.state == "failed" {
            lock.commit().await?;
            crate::workers::build_changed(&self.ctx, build_id).await?;
            return Ok(());
        }
        let result = build.process(db, &store, &settings.renderer_version).await;
        lock.commit().await?;
        match result {
            Ok(true) => {
                crate::billing::reload_quietly(&self.ctx, project.organization_id).await;
                crate::notify::after_spend(&self.ctx, project.organization_id).await;
                crate::workers::build_changed(&self.ctx, build_id).await?;
            }
            Ok(false) => tracing::debug!(build_id, "build waiting for renders"),
            Err(e) => {
                tracing::error!(build_id, error = %e, "processing build failed");
                let build = builds::Model::find_by_id(db, build_id).await?;
                let mut active = build.into_active_model();
                active.state = Set("failed".to_string());
                active.error = Set(Some(e.to_string()));
                active.update(db).await?;
                crate::workers::build_changed(&self.ctx, build_id).await?;
            }
        }
        Ok(())
    }
}
