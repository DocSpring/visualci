//! Makes and deletes a project's gallery thumbnails (`domain::gallery_thumbs::sync`), then has Cloudflare drop its
//! copies of the URLs that changed (the manifest, and each thumbnail made or deleted) when purges are configured.

use laravel::queue::{Queueable, job};

use crate::models::Project;

#[derive(Queueable)]
pub struct SyncGalleryThumbs {
    pub project_id: i64,
}

#[job(name = "gallery.thumbs", tries = 3, backoff = [1.minutes(), 10.minutes()])]
impl SyncGalleryThumbs {
    async fn handle(self) -> laravel::Result<()> {
        let Some(project) = Project::find(self.project_id).await? else { return Ok(()) };
        let synced = crate::domain::gallery_thumbs::sync(&project).await?;
        if synced.made + synced.deleted > 0 {
            tracing::info!(project_id = project.id, made = synced.made, deleted = synced.deleted, "gallery thumbnails");
        }
        if !synced.urls.is_empty() && super::purge_gallery::configured().is_some() {
            super::purge_gallery::PurgeGallery { build_id: None, project_id: Some(project.id), urls: synced.urls }
                .dispatch()
                .await?;
        }
        Ok(())
    }
}
