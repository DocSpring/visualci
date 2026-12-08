//! Fills in image previews every minute (`domain::blob_previews`), pushing `VISUALCI_BLOB_PREVIEWS_HEARTBEAT`: failing
//! when three runs in a row fail, or when it has fallen over an hour behind the images being stored.

use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};

use crate::domain::blob_previews::{self, BEHIND_MINUTES};
use crate::heartbeat::{self, Heartbeat};
use crate::storage::BlobStore;

#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct FillBlobPreviews;

// The timeout leaves room past the budget for the step under way when it runs out.
#[job(name = "blobs.previews", tries = 1, timeout = 3.minutes())]
impl FillBlobPreviews {
    async fn handle(self) -> laravel::Result<()> {
        let result = async { blob_previews::run(&BlobStore::current().await?, blob_previews::BUDGET).await }.await;
        let health = match &result {
            Err(e) => Err(e.to_string()),
            Ok(run) if run.behind => Err(format!("image previews are over {BEHIND_MINUTES} minutes behind")),
            Ok(_) => Ok(()),
        };
        if let Ok(run) = &result
            && run.filled + run.unreadable > 0
        {
            tracing::info!(
                filled = run.filled,
                unreadable = run.unreadable,
                backfilled = run.backfilled,
                "image previews"
            );
        }
        heartbeat::push_after(Heartbeat::BlobPreviews, health, 3).await;
        result.map(|_| ())
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(FillBlobPreviews).every_minute().without_overlapping().on_one_runner();
}
