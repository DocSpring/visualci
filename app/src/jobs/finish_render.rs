//! Finishes a render whose report a renderer sent (`domain::renders::accept`): checks its page images in the blob store
//! (each a PNG it uploaded, its bytes matching its hash), records its pages, and processes again the builds waiting on
//! it (`domain::renders::finish`). Queued by the report, and again by the renders sweep for a render `verifying` past
//! `renders::VERIFY_TIMEOUT_SECONDS` (a lost job). A check that keeps failing (the blob store down) fails the render on
//! its last try.

use laravel::queue::{Attempt, Queueable, job};

use crate::domain::renders;
use crate::storage::BlobStore;

#[derive(Queueable)]
pub struct FinishRender {
    pub render_id: i64,
}

/// Tries before the render fails.
const TRIES: u32 = 3;

// Checking a 2,000-page render's images reads them all from the blob store, 16 at a time: well within 5 minutes, and
// under the sweep's `VERIFY_TIMEOUT_SECONDS`, so it never queues the check again while a run is still working.
#[job(name = "renders.finish", timeout = 5.minutes(), tries = 3, backoff = [30.seconds(), 2.minutes()])]
impl FinishRender {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let store = BlobStore::current().await?;
        // Boxed: a sync queue (tests) runs this inside the request that dispatched it.
        match Box::pin(renders::finish(self.render_id, &store)).await {
            Ok(_) => Ok(()),
            Err(e) => {
                if attempt.number() >= TRIES {
                    renders::fail_unverified(self.render_id, &e.to_string()).await?;
                }
                Err(e)
            }
        }
    }
}
