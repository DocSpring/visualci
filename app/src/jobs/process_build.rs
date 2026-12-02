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
        // One run at a time per build (the advisory lock), all its writes together.
        let result = db::transaction(async |_| {
            processing::lock(id).await?;
            let build = Build::find_or_fail(id).await?;
            // Out of credits part-way (a large build's pages): stop here rather than draw the rest.
            let build = processing::charge_or_stop(build).await?;
            if build.state == "failed" {
                return Ok((true, build.project_id));
            }
            let project_id = build.project_id;
            Ok((processing::process(build, &store, &version).await?, project_id))
        })
        .await;
        match result {
            Ok((true, project_id)) => {
                if let Some(project) = crate::models::Project::find(project_id).await? {
                    CreditsSpent { organization_id: project.organization_id }.dispatch().await?;
                }
                BuildChanged { build_id: id }.dispatch().await?;
            }
            Ok((false, _)) => tracing::debug!(build_id = id, "build waiting for renders"),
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
