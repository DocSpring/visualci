//! Purging a gallery's URLs from Cloudflare in the background (`jobs::purge_gallery`): when it's turned off, after an
//! organization or project is renamed, and after a project is made public or private. See [`super::gallery`].

use super::gallery::{all_urls, manifest_urls, published};
use crate::models::{Organization, Project};

/// The project, when purges are configured (none to queue otherwise).
async fn purging(project_id: i64) -> laravel::Result<Option<Project>> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(None);
    }
    Ok(Some(Project::find_or_fail(project_id).await?))
}

/// Queue a purge of these URLs (`project_id`: the project whose last purge they extend, when it's a whole gallery).
async fn queue(project_id: Option<i64>, urls: Vec<String>) -> laravel::Result<()> {
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id, urls }.dispatch().await?;
    Ok(())
}

/// Every URL the project's gallery publishes, as they read under these slugs (an old one after a rename), with the
/// manifests: none when it publishes nothing.
async fn published_as(project: &Project, org: &str, slug: &str) -> laravel::Result<Vec<String>> {
    let published = published(project).await?;
    if published.is_empty() {
        return Ok(vec![]);
    }
    let app_url = crate::http::api::builds::app_url();
    let mut urls = manifest_urls(&app_url, org, slug);
    urls.extend(published.urls(&app_url, org, slug));
    Ok(urls)
}

/// Purge every gallery URL a project publishes now or published at its last purge, in the background: call it before
/// the gallery is turned off. Does nothing when purges aren't configured.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_project(project_id: i64) -> laravel::Result<()> {
    let Some(project) = purging(project_id).await? else { return Ok(()) };
    queue(Some(project_id), all_urls(&crate::http::api::builds::app_url(), &project).await?).await
}

/// Purge the URLs a project's gallery publishes, as they read under this organization slug: after a rename, for the old
/// slug (Cloudflare would serve its old answers for a day instead of the redirect) and the new one (which may hold a
/// redirect cached from an earlier rename the other way). Does nothing when purges aren't configured.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_old_slug(project_id: i64, old_slug: &str) -> laravel::Result<()> {
    let Some(project) = purging(project_id).await? else { return Ok(()) };
    let urls = published_as(&project, old_slug, &project.slug).await?;
    if urls.is_empty() { Ok(()) } else { queue(None, urls).await }
}

/// Purge a project's manifest, in the background: call it after the project is made public or private, since the
/// manifest links to its builds only while they're public (a cached copy would keep the links for a day after the
/// builds are made private). Does nothing when purges aren't configured or the gallery is off.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_manifest(project_id: i64) -> laravel::Result<()> {
    let Some(project) = purging(project_id).await?.filter(|p| p.gallery_enabled) else { return Ok(()) };
    let org = Organization::find_or_fail(project.organization_id).await?;
    queue(None, manifest_urls(&crate::http::api::builds::app_url(), &org.slug, &project.slug)).await
}

/// Purge the URLs a project's gallery publishes, as they read under its old project slug, after a rename (Cloudflare
/// would serve its old answers for a day). Does nothing when purges aren't configured or the gallery publishes nothing.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_old_project_slug(project_id: i64, old_slug: &str) -> laravel::Result<()> {
    let Some(project) = purging(project_id).await? else { return Ok(()) };
    let org = Organization::find_or_fail(project.organization_id).await?;
    let urls = published_as(&project, &org.slug, old_slug).await?;
    if urls.is_empty() { Ok(()) } else { queue(None, urls).await }
}
