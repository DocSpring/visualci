//! Builds a bulk download's archive (sc-8869, `domain::downloads`). Queued when a download is requested and no ready
//! or building one of the same build and filter is recent. A download left building by a job that stopped is replaced
//! on the next request after `downloads::STALE_MINUTES`.
//!
//! The job's timeout is above `downloads::BUILD_TIMEOUT`, the time the archive itself may take: with the queue's
//! default of a minute, a big build's archive (578 snapshots, VISUALCI-PROD-SERVER-8) was cut off by the worker and
//! left `building` until it went stale, so every request for it waited in vain.

use laravel::queue::{Queueable, job};

use crate::domain::downloads;
use crate::models::Download;
use crate::storage::BlobStore;

#[derive(Queueable)]
pub struct BuildDownload {
    pub download_id: i64,
}

#[job(name = "downloads.build", timeout = 15.minutes())]
impl BuildDownload {
    async fn handle(self) -> laravel::Result<()> {
        let Some(download) = Download::find(self.download_id).await? else { return Ok(()) };
        downloads::build(download, &BlobStore::current().await?).await
    }
}
