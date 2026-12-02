//! Builds a bulk download's archive (sc-8869, `models::downloads`). Enqueued when a download is requested and no
//! ready or building one of the same build and filter is recent. A download left building by a worker that stopped
//! is replaced on the next request after `downloads::STALE_MINUTES`.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{blobstore::BlobStore, models::downloads};

pub struct BuildDownloadWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct BuildDownloadWorkerArgs {
    pub download_id: i64,
}

#[async_trait]
impl BackgroundWorker<BuildDownloadWorkerArgs> for BuildDownloadWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: BuildDownloadWorkerArgs) -> Result<()> {
        let store = BlobStore::from_context(&self.ctx)?;
        let Some(download) = downloads::Entity::find_by_id(args.download_id).one(&self.ctx.db).await? else {
            return Ok(());
        };
        download.build(&self.ctx.db, &store).await?;
        Ok(())
    }
}
