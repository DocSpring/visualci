//! A project's default branch follows its repository's. Projects start on `main`, so before this a repository whose
//! default is `master`, `develop` or `v3` (antvis/l7) had its default branch's builds treated as any other branch's:
//! no README badge, no gallery, no first-build approval, and the wrong baselines kept.

use laravel::db;

/// Record the branch the forge names as a project's repository's default, and move the project to it when the project
/// is still on the repository's previous default (or, the first time, still on `main`, where every project started):
/// an owner who picked another branch on purpose stays on it. GitHub's checks call it from `open_source::check`, and
/// GitLab's link and hourly sync with GitLab's `default_branch`. Returns whether the project moved.
///
/// # Errors
/// On a database error.
pub async fn follow(project_id: i64, branch: &str) -> laravel::Result<bool> {
    if branch.is_empty() {
        return Ok(false);
    }
    // Both read the row as it was: the project moves only from the repository's previous default (`main` before any).
    let moved: Option<String> = db::query!(
        "UPDATE projects SET default_branch = {branch}, updated_at = now() \
         WHERE id = {project_id} AND default_branch <> {branch} \
           AND default_branch = COALESCE(repository_default_branch, 'main') \
           AND repository_default_branch IS DISTINCT FROM {branch} \
         RETURNING COALESCE(repository_default_branch, 'main')"
    )
    .scalar()
    .await?;
    db::query!(
        "UPDATE projects SET repository_default_branch = {branch} \
         WHERE id = {project_id} AND repository_default_branch IS DISTINCT FROM {branch}"
    )
    .update()
    .await?;
    if moved.is_none() {
        return Ok(false);
    }
    let p = crate::models::Project::find_or_fail(project_id).await?;
    tracing::info!(project_id, from = moved, to = branch, "project follows its repository's default branch");
    // Its README badges read its default branch
    let org = crate::models::Organization::find_or_fail(p.organization_id).await?;
    if let Err(e) = crate::domain::badges::purge(&org.slug, &p.slug).await {
        tracing::error!(project_id, error = %e, "couldn't purge the badges of a project whose default branch changed");
    }
    Ok(true)
}
