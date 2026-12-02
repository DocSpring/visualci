//! Processes a finalized build: confirms uploads, queues renders, and once they're done compares and concludes. Queued
//! when a build's last shard finalizes, and again whenever a render it waits on finishes: dispatches for one build
//! within a few seconds run once (a build of 1,000 PDFs finishing its renders together is one run, not 1,000).

use laravel::db;
use laravel::queue::{Queueable, job};

use crate::domain::processing;
use crate::events::{BuildChanged, CreditsSpent};
use crate::models::Build;
use crate::storage::BlobStore;

#[derive(Queueable)]
pub struct ProcessBuild {
    pub build_id: i64,
}

#[job(name = "builds.process", debounce_for = 3.seconds(), max_wait = 30.seconds())]
impl ProcessBuild {
    fn debounce_id(&self) -> i64 {
        self.build_id
    }

    async fn handle(self) -> laravel::Result<()> {
        let id = self.build_id;
        let store = BlobStore::current().await?;
        let version = crate::http::api::builds::renderer_version();
        // Charge what the build has used so far in a short transaction of its own: the organization's row is locked
        // only while it's charged, never for a whole run, and what's charged stays charged if the run fails.
        let charged = db::transaction(async |_| {
            processing::lock(id).await?;
            let build = Build::find_or_fail(id).await?;
            if build.state == "processing" {
                processing::charge(&build).await?;
            }
            Ok(build)
        })
        .await?;
        if charged.state != "processing" {
            return Ok(());
        }
        // Out of credits part-way (a large build's pages): stop here rather than draw the rest. Outside any
        // transaction, so billing's listeners (an automatic reload charges the card) run on committed data.
        let build = processing::stop_if_out_of_credits(charged).await?;
        if build.state == "failed" {
            processing::drop_unneeded_renders(id).await?;
            finished(id, build.project_id).await?;
            return Ok(());
        }
        // One run at a time per build (the advisory lock), all its comparison writes together.
        let result = db::transaction(async |_| {
            processing::lock(id).await?;
            let build = Build::find_or_fail(id).await?;
            if build.state != "processing" {
                return Ok(false);
            }
            processing::process(build, &store, &version).await
        })
        .await;
        match result {
            Ok(true) => finished(id, build.project_id).await?,
            Ok(false) => tracing::debug!(build_id = id, "build waiting for renders"),
            Err(e) => {
                tracing::error!(build_id = id, error = %e, "processing a build failed");
                let error = Some(e.to_string());
                if let Some(mut build) = Build::find(id).await? {
                    laravel::model::update!(build { state: "failed", error }).await?;
                }
                BuildChanged { build_id: id }.dispatch().await?;
            }
        }
        Ok(())
    }
}

/// The build concluded (or stopped): billing hears what was spent, and its checks, comment and pages follow.
async fn finished(build_id: i64, project_id: i64) -> laravel::Result<()> {
    if let Some(project) = crate::models::Project::find(project_id).await? {
        CreditsSpent { organization_id: project.organization_id }.dispatch().await?;
    }
    BuildChanged { build_id }.dispatch().await?;
    Ok(())
}
