//! Makes and deletes a project's gallery thumbnails (`domain::gallery_thumbs::sync`), then has Cloudflare drop its
//! copies of the URLs that changed (the manifest, and each thumbnail made or deleted) when purges are configured.
//! A sync starts new thumbnails for [`gallery_thumbs::BUDGET`] at most; when some are left, the job queues itself
//! again for them, so a gallery's first sync (dozens of thumbnails) never runs into the job's timeout.

use std::future::IntoFuture as _;

use laravel::queue::{Queueable, job};

use crate::domain::gallery_thumbs;
use crate::models::Project;

#[derive(Queueable)]
pub struct SyncGalleryThumbs {
    pub project_id: i64,
}

// The timeout leaves room past the budget for the thumbnails still being made when it runs out, the deletions and the
// purge: a run that ends by its budget never meets it.
#[job(name = "gallery.thumbs", tries = 3, timeout = 3.minutes(), backoff = [1.minutes(), 10.minutes()])]
impl SyncGalleryThumbs {
    async fn handle(self) -> laravel::Result<()> {
        let Some(project) = Project::find(self.project_id).await? else { return Ok(()) };
        // Boxed: a sync queue (tests) runs this inside the request or the build processing that queued it.
        let synced = Box::pin(gallery_thumbs::sync(&project, gallery_thumbs::BUDGET)).await?;
        if synced.made + synced.deleted > 0 {
            tracing::info!(
                project_id = project.id,
                made = synced.made,
                deleted = synced.deleted,
                more = synced.more,
                "gallery thumbnails"
            );
        }
        if !synced.urls.is_empty() && super::purge_gallery::configured().is_some() {
            super::purge_gallery::PurgeGallery { build_id: None, project_id: Some(project.id), urls: synced.urls }
                .dispatch()
                .await?;
        }
        if synced.more {
            // Boxed: a sync queue (tests) runs the next one inside this one.
            Box::pin(Self { project_id: project.id }.dispatch().into_future()).await?;
        }
        Ok(())
    }
}
