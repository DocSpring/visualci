//! Purging a gallery's URLs from Cloudflare in the background (`jobs::purge_gallery`): when it's turned off, after an
//! organization or project is renamed, and after a project is made public or private. See [`super::gallery`].

use super::gallery::{all_urls, manifest_urls, published};
use crate::models::{Organization, Project};

/// Purge every gallery URL a project publishes now or published at its last purge, in the background: call it before
/// the gallery is turned off. Does nothing when purges aren't configured.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_project(project_id: i64) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let project = Project::find_or_fail(project_id).await?;
    let urls = all_urls(&crate::http::api::builds::app_url(), &project).await?;
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: Some(project_id), urls }.dispatch().await?;
    Ok(())
}

/// Purge the URLs a project's gallery publishes, as they read under this organization slug: after a rename, for the old
/// slug (Cloudflare would serve its old answers for a day instead of the redirect) and the new one (which may hold a
/// redirect cached from an earlier rename the other way). Does nothing when purges aren't configured.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_old_slug(project_id: i64, old_slug: &str) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let project = Project::find_or_fail(project_id).await?;
    let published = published(&project).await?;
    if published.is_empty() {
        return Ok(());
    }
    let app_url = crate::http::api::builds::app_url();
    let mut urls = manifest_urls(&app_url, old_slug, &project.slug);
    urls.extend(published.urls(&app_url, old_slug, &project.slug));
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: None, urls }.dispatch().await?;
    Ok(())
}

/// Purge a project's manifest, in the background: call it after the project is made public or private, since the
/// manifest links to its builds only while they're public (a cached copy would keep the links for a day after the
/// builds are made private). Does nothing when purges aren't configured or the gallery is off.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_manifest(project_id: i64) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let project = Project::find_or_fail(project_id).await?;
    if !project.gallery_enabled {
        return Ok(());
    }
    let org = Organization::find_or_fail(project.organization_id).await?;
    let urls = manifest_urls(&crate::http::api::builds::app_url(), &org.slug, &project.slug);
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: None, urls }.dispatch().await?;
    Ok(())
}

/// Purge the URLs a project's gallery publishes, as they read under its old project slug, after a rename (Cloudflare
/// would serve its old answers for a day). Does nothing when purges aren't configured or the gallery publishes nothing.
///
/// # Errors
/// On a database error, or when the job can't be queued.
pub async fn purge_old_project_slug(project_id: i64, old_slug: &str) -> laravel::Result<()> {
    if crate::jobs::purge_gallery::configured().is_none() {
        return Ok(());
    }
    let project = Project::find_or_fail(project_id).await?;
    let published = published(&project).await?;
    if published.is_empty() {
        return Ok(());
    }
    let org = Organization::find_or_fail(project.organization_id).await?;
    let app_url = crate::http::api::builds::app_url();
    let mut urls = manifest_urls(&app_url, &org.slug, old_slug);
    urls.extend(published.urls(&app_url, &org.slug, old_slug));
    crate::jobs::purge_gallery::PurgeGallery { build_id: None, project_id: None, urls }.dispatch().await?;
    Ok(())
}
