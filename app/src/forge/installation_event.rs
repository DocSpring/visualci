//! GitHub's App installed on repositories or removed from them (`installation` and `installation_repositories`
//! webhooks): their projects' links follow at once. A removed link says why on the project's page, with the fix, and
//! the line goes when the App has the repository again (sc-11971).

use std::collections::HashSet;

use laravel::db;
use serde_json::{Value, json};

use super::Repository;
use super::github_app;
use super::link_lost::{self, Lost};
use super::webhooks::{inline_github, linked_any, recheck_organizations};
use crate::config::GithubApp;

/// Attach `installation` to the projects linked to `repositories`, or detach `previous` (`installation` `None`).
///
/// # Errors
/// On a database error, or GitHub not answering in time.
pub(super) async fn handle(
    app: &GithubApp,
    installation: Option<String>,
    previous: Option<&String>,
    repositories: &[Repository],
    lost: Option<Lost>,
) -> laravel::Result<Value> {
    let mut changes = Vec::new();
    for p in linked_any(repositories).await? {
        // Removal only from the installation being removed; a project already on another keeps it
        if previous.is_some() && p.installation.as_ref() != previous {
            continue;
        }
        if p.installation == installation {
            continue;
        }
        changes.push(p);
    }
    // A stale or redelivered "created" mustn't attach an installation that's gone
    if !changes.is_empty()
        && let Some(id) = &installation
        && !inline_github(github_app::installation_exists(app, id)).await?
    {
        return Ok(json!({ "ignored": "no such installation" }));
    }
    let mut affected = HashSet::new();
    for p in &changes {
        let (id, to) = (p.id, installation.clone());
        db::query!(
            "UPDATE projects SET forge_installation = {to}, \
               link_lost = CASE WHEN {to}::text IS NULL THEN link_lost END, \
               link_lost_reason = CASE WHEN {to}::text IS NULL THEN link_lost_reason END, updated_at = now() WHERE id = {id}"
        )
        .update()
        .await?;
        if installation.is_none() {
            link_lost::say_lost(id, lost.unwrap_or(Lost::Reach)).await?;
        }
        affected.insert(p.organization_id);
    }
    recheck_organizations(affected.into_iter().collect()).await?;
    let changed = changes.len();
    Ok(if installation.is_some() { json!({ "linked": changed }) } else { json!({ "unlinked": changed }) })
}
