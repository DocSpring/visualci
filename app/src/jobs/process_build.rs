//! Processes a finalized build: confirms uploads, queues renders, and once they're done compares and concludes. Queued
//! when a build's last shard finalizes, and again whenever a render it waits on finishes: dispatches for one build
//! within a few seconds run once (a build of 1,000 PDFs finishing its renders together is one run, not 1,000).

use laravel::queue::{Queueable, job};

use crate::domain::processing;
use crate::storage::BlobStore;

#[derive(Queueable)]
pub struct ProcessBuild {
    pub build_id: i64,
}

// A big build downloads, decodes and diffs thousands of images: 15 minutes, well within the build's processing lock
// (`processing::HOLD_MINUTES`), so the lock always outlives the run that holds it.
#[job(name = "builds.process", debounce_for = 3.seconds(), max_wait = 30.seconds(), timeout = 15.minutes())]
impl ProcessBuild {
    fn debounce_id(&self) -> i64 {
        self.build_id
    }

    async fn handle(self) -> laravel::Result<()> {
        let store = BlobStore::current().await?;
        let version = crate::http::api::builds::renderer_version();
        // Boxed: a sync queue (tests) runs this inside the request that dispatched it.
        Box::pin(processing::run(self.build_id, &store, &version)).await
    }
}
