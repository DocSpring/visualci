//! After a default-branch CI build changes (processed, approved, rejected), purge Cloudflare's copies of the gallery
//! URLs it touches: each published screenshot it has, and the project's manifest. One URL per screenshot, so a purge
//! is exact. Without `VISUALCI_CLOUDFLARE_ZONE_ID` and `VISUALCI_CLOUDFLARE_PURGE_TOKEN` (development) it does nothing;
//! a failed purge fails the job so the queue tries it again.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    models::{_entities::organizations, builds, gallery, projects, snapshots},
    settings::Settings,
};

pub struct GalleryPurgeWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct GalleryPurgeWorkerArgs {
    /// The build whose change may have made gallery URLs stale.
    #[serde(default)]
    pub build_id: Option<i64>,
    /// URLs to purge as they are (a gallery turned off).
    #[serde(default)]
    pub urls: Vec<String>,
}

/// The URLs a build's change can make stale: its changed, added or removed published screenshots' (an unchanged one's
/// cached copy is still right, and purging it would only cost a credit), and the manifest. Empty when the build isn't
/// a CI build on the default branch or the project publishes nothing.
///
/// # Errors
/// On a database error.
pub async fn stale_urls(db: &DatabaseConnection, app_url: &str, build: &builds::Model) -> Result<Vec<String>> {
    let project = projects::Model::find_by_id(db, build.project_id).await?;
    if build.mode != "ci" || build.branch != project.default_branch {
        return Ok(vec![]);
    }
    let published = gallery::published(db, &project).await?;
    if published.items.is_empty() {
        return Ok(vec![]);
    }
    let org = organizations::Entity::find_by_id(project.organization_id).one(db).await?.ok_or(Error::NotFound)?;
    let names: std::collections::HashSet<String> = snapshots::Model::for_build(db, build.id)
        .await?
        .into_iter()
        .filter(|s| s.state != "unchanged")
        .map(|s| s.name)
        .collect();
    let mut urls = vec![gallery::manifest_url(app_url, &org.slug, &project.slug)];
    urls.extend(
        published
            .items
            .iter()
            .filter(|i| names.contains(&i.name))
            .map(|i| gallery::item_url(app_url, &org.slug, &project.slug, &i.path)),
    );
    Ok(urls)
}

/// Ask Cloudflare to drop these URLs, 30 at a time (its limit per call).
async fn purge(zone: &str, token: &str, urls: &[String]) -> Result<()> {
    let client = reqwest::Client::new();
    for batch in urls.chunks(30) {
        let response = client
            .post(format!("https://api.cloudflare.com/client/v4/zones/{zone}/purge_cache"))
            .bearer_auth(token)
            .json(&serde_json::json!({ "files": batch }))
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| Error::string(&format!("Cloudflare purge: {e}")))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(Error::string(&format!(
                "Cloudflare purge: HTTP {status}: {}",
                body.chars().take(300).collect::<String>()
            )));
        }
    }
    Ok(())
}

#[async_trait]
impl BackgroundWorker<GalleryPurgeWorkerArgs> for GalleryPurgeWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: GalleryPurgeWorkerArgs) -> Result<()> {
        let (Ok(zone), Ok(token)) =
            (std::env::var("VISUALCI_CLOUDFLARE_ZONE_ID"), std::env::var("VISUALCI_CLOUDFLARE_PURGE_TOKEN"))
        else {
            return Ok(());
        };
        if zone.is_empty() || token.is_empty() {
            return Ok(());
        }
        let settings = Settings::from_context(&self.ctx)?;
        let mut urls = args.urls;
        if let Some(id) = args.build_id {
            let build = builds::Model::find_by_id(&self.ctx.db, id).await?;
            urls.extend(stale_urls(&self.ctx.db, settings.app_url(), &build).await?);
        }
        if urls.is_empty() {
            return Ok(());
        }
        purge(&zone, &token, &urls).await?;
        tracing::info!(build_id = args.build_id, purged = urls.len(), "gallery purged");
        Ok(())
    }
}

/// Purge every URL a project publishes now (before its gallery is turned off), in the background.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_project_later(ctx: &AppContext, project: &projects::Model) -> Result<()> {
    let settings = Settings::from_context(ctx)?;
    let published = gallery::published(&ctx.db, project).await?;
    if published.items.is_empty() {
        return Ok(());
    }
    let org = organizations::Entity::find_by_id(project.organization_id).one(&ctx.db).await?.ok_or(Error::NotFound)?;
    let app = settings.app_url();
    let mut urls = vec![gallery::manifest_url(app, &org.slug, &project.slug)];
    urls.extend(published.items.iter().map(|i| gallery::item_url(app, &org.slug, &project.slug, &i.path)));
    GalleryPurgeWorker::perform_later(ctx, GalleryPurgeWorkerArgs { build_id: None, urls }).await?;
    Ok(())
}
