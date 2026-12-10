//! Purges Cloudflare's copies of public gallery URLs (`domain::gallery`) and README badges (`domain::badges`): after a CI build changes (processed, approved,
//! rejected: the `BuildChanged` listener queues it), each published screenshot it changed and the project's manifest,
//! and every URL the project published at its last purge that it doesn't publish now (a screenshot removed, a group
//! dropped, the gallery turned off); or a list of URLs as they are (`gallery::purge_project`). One URL per screenshot, so
//! a purge is exact. Without `VISUALCI_CLOUDFLARE_ZONE_ID` and `VISUALCI_CLOUDFLARE_PURGE_TOKEN` (development) nothing is
//! queued. A failed purge is tried again; one that used up its tries is logged as an error and recorded in
//! `gallery_purge_failures`, which `/status` counts (`gallery_purges_failed`).

use std::collections::BTreeSet;

use laravel::db;
use laravel::queue::{Queueable, job};

use crate::config::Cloudflare;
use crate::domain::gallery;
use crate::models::{Build, Project};

#[derive(Queueable)]
pub struct PurgeGallery {
    /// The build whose change may have made gallery URLs stale.
    pub build_id: Option<i64>,
    /// The project, when there's no build (`gallery::purge_project`).
    pub project_id: Option<i64>,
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

/// What a purge does: the URLs to purge, and the project with what it publishes now (recorded once the purge worked).
pub struct Plan {
    pub urls: Vec<String>,
    pub project: Option<Project>,
    pub current: Vec<String>,
}

impl PurgeGallery {
    /// Work out what to purge: the URLs given, the build's stale ones, and those published at the last purge but not
    /// now.
    ///
    /// # Errors
    /// On a database error.
    pub async fn plan(&self) -> laravel::Result<Plan> {
        let app_url = crate::http::api::builds::app_url();
        let mut urls: BTreeSet<String> = self.urls.iter().cloned().collect();
        let build = match self.build_id {
            Some(id) => Build::find(id).await?,
            None => None,
        };
        let project_id = self.project_id.or(build.as_ref().map(|b| b.project_id));
        let project = match project_id {
            Some(id) => Project::find(id).await?,
            None => None,
        };
        if let Some(build) = &build {
            urls.extend(gallery::stale_urls(&app_url, build).await?);
        }
        // A default-branch CI build's change (finished, failed, approved) changes its project's README badges.
        if let (Some(build), Some(project)) = (&build, &project)
            && build.mode == "ci"
            && build.branch == project.default_branch
            && let Some(org) = crate::models::Organization::find(project.organization_id).await?
        {
            urls.extend(crate::domain::badges::urls(&app_url, &org.slug, &project.slug));
        }
        let mut current = Vec::new();
        if let Some(project) = &project {
            current = gallery::all_urls(&app_url, project).await?;
            let previous: Vec<String> = serde_json::from_value(project.gallery_urls.clone()).unwrap_or_default();
            urls.extend(previous.into_iter().filter(|u| !current.contains(u)));
        }
        Ok(Plan { urls: urls.into_iter().collect(), project, current })
    }

    /// Record a purge that used up its tries: an error in the log, and a row `/status` counts.
    ///
    /// # Errors
    /// On a database error.
    pub async fn record_failure(&self, error: &str) -> laravel::Result<()> {
        tracing::error!(build_id = self.build_id, project_id = self.project_id, error, "gallery purge failed for good");
        let project_id = match (self.project_id, self.build_id) {
            (Some(id), _) => Some(id),
            (None, Some(build_id)) => Build::find(build_id).await?.map(|b| b.project_id),
            (None, None) => None,
        };
        let (build_id, urls) = (self.build_id, serde_json::json!(self.urls));
        db::query!(
            "INSERT INTO gallery_purge_failures (project_id, build_id, urls, error) \
             VALUES ({project_id}, {build_id}, {urls}, {error})"
        )
        .insert()
        .await?;
        Ok(())
    }
}

#[job(name = "gallery.purge", tries = 5, backoff = [1.minutes(), 5.minutes(), 15.minutes(), 1.hours()])]
impl PurgeGallery {
    async fn handle(self) -> laravel::Result<()> {
        let Some(cloudflare) = configured() else { return Ok(()) };
        let plan = self.plan().await?;
        if !plan.urls.is_empty() {
            purge(&cloudflare, &plan.urls).await?;
            tracing::info!(build_id = self.build_id, purged = plan.urls.len(), "gallery purged");
        }
        if let Some(project) = plan.project {
            let (id, current) = (project.id, serde_json::json!(plan.current));
            db::query!("UPDATE projects SET gallery_urls = {current} WHERE id = {id}").update().await?;
        }
        Ok(())
    }

    async fn failed(self, error: &laravel::Error) {
        if let Err(e) = self.record_failure(&error.to_string()).await {
            tracing::error!(error = %e, "recording a failed gallery purge failed");
        }
    }
}
