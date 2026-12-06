//! Unpacks a client's bundle upload (sc-8868 part 3, `domain::bundles`): queued when the client completes it, and by
//! the sweep when no job took it. Runs once per bundle (a conditional update claims it); a run that stops part-way
//! leaves it unpacking, and the sweep fails it after `bundles::STALE_AFTER_MINUTES`.

use laravel::queue::{Queueable, job};

use crate::domain::bundles;
use crate::models::BundleUpload;
use crate::storage::BlobStore;

#[derive(Queueable)]
pub struct UnpackBundle {
    pub bundle_id: i64,
}

// Its own queue and worker (worker-bundles): an unpack takes minutes, and on the default queue two of them held two of
// the three workers while builds waited (6 Dec 2026).
#[job(name = "bundles.unpack", queue = "bundles", timeout = 15.minutes())]
impl UnpackBundle {
    async fn handle(self) -> laravel::Result<()> {
        let Some(bundle) = BundleUpload::find(self.bundle_id).await? else { return Ok(()) };
        // Boxed: a sync queue (tests) runs this inside the request that dispatched it.
        Box::pin(bundles::unpack(bundle, &BlobStore::current().await?)).await
    }
}
