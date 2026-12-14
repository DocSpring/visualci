//! Processes a finalized build: confirms uploads, queues renders, and once they're done compares and concludes. Queued
//! when a build's last shard finalizes, and again whenever a render it waits on finishes: dispatches for one build
//! within a few seconds run once (a build of 1,000 PDFs finishing its renders together is one run, not 1,000).

use laravel::queue::{Attempt, Queueable, job};

use crate::domain::processing;
use crate::storage::BlobStore;

#[derive(Queueable)]
pub struct ProcessBuild {
    pub build_id: i64,
}

// A big build downloads, decodes and diffs thousands of images: 15 minutes. The build's processing lock is renewed
// while the run works (`processing::HOLD_SECONDS`), so it outlasts a live run and lapses soon after a killed one.
// Tried again when a run is cut off (its worker killed by a deploy, or the timeout): a run that fails part-way marks
// the build failed itself and doesn't come back here. The first retry waits out a killed run's hold on the build
// (`processing::HOLD_SECONDS`). The sweep re-runs builds stuck in processing as well. One try more than
// `processing::RUNS`: a run killed on its last try (out of memory) leaves the next one to fail the build saying so
// (`processing::give_up`), rather than the queue failing the job for its tries alone. Tries that ran out without a worker
// dying leave the build for the sweep, as before.
#[job(
    name = "builds.process",
    debounce_for = 3.seconds(),
    max_wait = 30.seconds(),
    timeout = 15.minutes(),
    tries = 4,
    backoff = [90.seconds(), 5.minutes()]
)]
impl ProcessBuild {
    fn debounce_id(&self) -> i64 {
        self.build_id
    }

    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        // Every line the run writes names its build, for the admin `logs` tool (`domain::logs`).
        laravel::context::add("build_id", self.build_id);
        if attempt.number() > processing::RUNS {
            match processing::give_up(self.build_id).await? {
                processing::GaveUp::Died(error) | processing::GaveUp::Tries(error) => {
                    attempt.fail(laravel::Error::msg(error));
                }
                processing::GaveUp::Nothing => {}
            }
            return Ok(());
        }
        // A deploy's SIGTERM stops the run between snapshots and queues the build again (`domain::shutdown`).
        crate::domain::shutdown::watch();
        let store = BlobStore::current().await?;
        let version = crate::http::api::builds::renderer_version();
        // Boxed: a sync queue (tests) runs this inside the request that dispatched it.
        Box::pin(processing::run(self.build_id, &store, &version)).await
    }
}
