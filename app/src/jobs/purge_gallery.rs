//! Purges Cloudflare's copies of public gallery URLs (`domain::gallery`): after a default-branch CI build changes
//! (processed, approved, rejected: the `BuildChanged` listener queues it), each published screenshot it changed and the
//! project's manifest; or a list of URLs as they are (a gallery turned off). One URL per screenshot, so a purge is
//! exact. Without `VISUALCI_CLOUDFLARE_ZONE_ID` and `VISUALCI_CLOUDFLARE_PURGE_TOKEN` (development) nothing is queued;
//! a failed purge fails the job so the queue tries it again.

use laravel::queue::{Queueable, job};

use crate::config::Cloudflare;
use crate::domain::gallery;
use crate::models::Build;

#[derive(Queueable)]
pub struct PurgeGallery {
    /// The build whose change may have made gallery URLs stale.
    pub build_id: Option<i64>,
    /// URLs to purge as they are.
    pub urls: Vec<String>,
}

/// Whether purges are configured: Cloudflare's zone and a token that may purge it.
#[must_use]
pub fn configured() -> Option<Cloudflare> {
    let settings = laravel::config();
    let c = settings.section::<Cloudflare>().clone();
    (!c.zone_id.is_empty() && !c.purge_token.is_empty()).then_some(c)
}

/// Ask Cloudflare to drop these URLs, 30 at a time (its limit per call). A client per purge: an HTTP client held
/// across the application's runtimes breaks.
async fn purge(cloudflare: &Cloudflare, urls: &[String]) -> laravel::Result<()> {
    let client = reqwest::Client::new();
    for batch in urls.chunks(30) {
        let response = client
            .post(format!("https://api.cloudflare.com/client/v4/zones/{}/purge_cache", cloudflare.zone_id))
            .bearer_auth(&cloudflare.purge_token)
            .json(&serde_json::json!({ "files": batch }))
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| laravel::Error::msg(format!("Cloudflare purge: {e}")))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(laravel::Error::msg(format!(
                "Cloudflare purge: HTTP {status}: {}",
                body.chars().take(300).collect::<String>()
            )));
        }
    }
    Ok(())
}

#[job(name = "gallery.purge")]
impl PurgeGallery {
    async fn handle(self) -> laravel::Result<()> {
        let Some(cloudflare) = configured() else { return Ok(()) };
        let mut urls = self.urls;
        if let Some(id) = self.build_id
            && let Some(build) = Build::find(id).await?
        {
            urls.extend(gallery::stale_urls(&crate::http::api::builds::app_url(), &build).await?);
        }
        if urls.is_empty() {
            return Ok(());
        }
        purge(&cloudflare, &urls).await?;
        tracing::info!(build_id = self.build_id, purged = urls.len(), "gallery purged");
        Ok(())
    }
}

/// Purge every URL a project publishes now (before its gallery is turned off), in the background.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_project_later(project: &crate::models::Project) -> laravel::Result<()> {
    if configured().is_none() {
        return Ok(());
    }
    let urls = gallery::all_urls(&crate::http::api::builds::app_url(), project).await?;
    if !urls.is_empty() {
        PurgeGallery { build_id: None, urls }.dispatch().await?;
    }
    Ok(())
}
