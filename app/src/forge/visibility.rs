//! A project's visibility follows its repository's (sc-12351): there's no setting.

use crate::notify::{self, Kind, To};
use laravel::db;

/// A project is public exactly when the repository it links is (sc-12351; Nathan, 11 Dec 2026: "public GitHub repo =
/// public project. End of story."): there's no setting. Record what the forge said about its repository's visibility
/// and make the project follow it. One that goes private gets a notice and its admins an email; either way its
/// gallery manifest and README badges are purged, since they show its builds only while they're public (sc-10006,
/// sc-8901). GitHub's checks
/// call it from `open_source::record`; GitLab's link and hourly sync call it with GitLab's `visibility`. Returns whether the
/// project changed.
///
/// # Errors
/// On a database error.
pub async fn follow_repository(project_id: i64, repository_public: bool) -> laravel::Result<bool> {
    let Some(p) = crate::models::Project::find(project_id).await? else { return Ok(false) };
    let public = repository_public && p.repository_url.is_some();
    let (made_private, made_public) = (p.public && !public, !p.public && public);
    let notice = made_private.then(|| match p.repository_url {
        Some(_) => format!("The repository for {} is private now, so its builds are no longer public.", p.slug),
        None => format!("{} isn't linked to a repository now, so its builds are no longer public.", p.slug),
    });
    db::query!(
        "UPDATE projects SET repository_public = {repository_public}, public = {public}, \
           notice = COALESCE({notice}, notice), updated_at = now() WHERE id = {project_id}"
    )
    .update()
    .await?;
    if made_private {
        tracing::info!(project_id, "project made private: its repository isn't public");
        let (org, now) = (p.organization_id, laravel::now().timestamp().as_second());
        let kind = Kind::MadePrivate { project: p.slug.clone() };
        notify::queue(&kind, To::Admins(org), None, &format!("made_private:{project_id}:{now}")).await?;
    } else if made_public {
        tracing::info!(project_id, "project made public: its repository is public");
    }
    // After the notice, which a failed purge mustn't lose: the next check sees the project changed already.
    if made_private || made_public {
        if let Err(e) = crate::domain::gallery::purge_manifest(project_id).await {
            tracing::error!(project_id, error = %e, "couldn't purge the gallery manifest of a project made public or private");
        }
        // Its README badges are served only while it's public (sc-8901)
        let org = crate::models::Organization::find_or_fail(p.organization_id).await?;
        if let Err(e) = crate::domain::badges::purge(&org.slug, &p.slug).await {
            tracing::error!(project_id, error = %e, "couldn't purge the badges of a project made public or private");
        }
    }
    Ok(made_private || made_public)
}
