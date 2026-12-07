//! Finishes a render whose report a renderer sent (`domain::renders::accept`): checks its page images in the blob store
//! (each a PNG it uploaded, its bytes matching its hash), records its pages, and processes again the builds waiting on
//! it (`domain::renders::finish`). Queued by the report, and again by the renders sweep for a render `verifying` that no
//! run is working on (`renders::VERIFY_RECHECK_SECONDS`): a lost job, or one an old worker refused during a deploy
//! ("no job named renders.finish" in failed jobs; the sweep queues it again within about two minutes). A run holds the
//! render while it works (`finishing_until`), so two runs never check it at once. A check that keeps failing fails the
//! render on its last try, unless the database or the blob store is out of reach: that render stays verifying, and the
//! sweep fails it only once it still can't be checked an hour after its report.

use laravel::queue::{Attempt, Queueable, job};

use crate::domain::renders;
use crate::storage::BlobStore;

#[derive(Queueable)]
pub struct FinishRender {
    pub render_id: i64,
}

/// Tries before the render fails.
const TRIES: u32 = 3;

// Checking a 2,000-page render's images reads them all from the blob store, 16 at a time: well within 2 minutes, and
// within the run's hold on the render (`renders::FINISH_LEASE_SECONDS`). Every try with its backoff (3 × 2 min + 80 s)
// ends well before the sweep gives up on the render (an hour). Dispatches for one render within a second run once.
#[job(
    name = "renders.finish",
    debounce_for = 1.seconds(),
    max_wait = 5.seconds(),
    timeout = 2.minutes(),
    tries = 3,
    backoff = [20.seconds(), 60.seconds()]
)]
impl FinishRender {
    fn debounce_id(&self) -> i64 {
        self.render_id
    }

    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let store = BlobStore::current().await?;
        // Boxed: a sync queue (tests) runs this inside the request that dispatched it.
        Box::pin(run(self.render_id, &store, attempt.number() >= TRIES)).await
    }
}

/// One try: finish the render. A try that fails is tried again, unless it's the last, which fails the render saying why
/// (and succeeds: the render records the failure).
///
/// # Errors
/// On a database, storage or queue error, before the last try.
pub async fn run(render_id: i64, store: &BlobStore, last_try: bool) -> laravel::Result<()> {
    match renders::finish(render_id, store).await {
        Ok(_) => Ok(()),
        // The database or the store out of reach isn't the render's fault: left verifying, the renders sweep queues it
        // again, and fails it if it still can't be checked an hour after its report.
        Err(e) if last_try && !crate::domain::outage::out_of_reach(&e) => {
            tracing::error!(render = render_id, error = %e, "checking a render's page images failed on its last try");
            renders::fail_unverified(render_id, &e.to_string()).await
        }
        Err(e) => Err(e),
    }
}
