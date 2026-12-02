//! The "Set up VisualCI" checklist (sc-8900, ported from today's server): each step ticks itself from what has actually
//! happened, with no "mark done". An organization's admins can close it, or open it again.

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde_json::{Value, json};

use super::Role;
use crate::models::User;

pub fn routes(route: &mut Router) {
    route.post("/api/ui/orgs/{org}/setup", update);
}

/// The steps, in order.
pub const STEPS: &[&str] = &["connect_agent", "create_project", "install_github_app", "add_to_ci", "review_changes"];

/// The checklist for an organization as `user_pid` sees it (a connected agent is per person: an MCP connection, or a
/// personal token that has been used; with no person, such as a project token, it isn't done): each step and whether
/// it's done, the next one, whether it's complete (a build has been approved) and whether someone closed it. Callers
/// check first that the person may see the organization: this reads it as asked.
///
/// # Errors
/// On a database error.
pub async fn state(org_id: i64, user_pid: Option<laravel::str::Uuid>) -> laravel::Result<Value> {
    // An OAuth token's subject is the person's pid as text; the users table is matched on the uuid, by its index
    let subject = user_pid.map(|p| p.to_string());
    let row = db::query!(
        "SELECT \
           {subject}::text IS NOT NULL AND ( \
             EXISTS (SELECT 1 FROM oauth_tokens t WHERE t.subject = {subject}) \
             OR EXISTS (SELECT 1 FROM user_tokens ut JOIN users u ON u.id = ut.user_id \
                        WHERE u.pid = {subject}::uuid AND ut.last_used_at IS NOT NULL)) AS connect_agent, \
           EXISTS (SELECT 1 FROM projects WHERE organization_id = {org_id}) AS create_project, \
           EXISTS (SELECT 1 FROM projects WHERE organization_id = {org_id} AND forge_installation IS NOT NULL) \
             AS install_github_app, \
           EXISTS (SELECT 1 FROM builds b JOIN projects p ON p.id = b.project_id \
                   WHERE p.organization_id = {org_id} AND b.mode = 'ci') AS add_to_ci, \
           EXISTS (SELECT 1 FROM reviews r JOIN builds b ON b.id = r.build_id JOIN projects p ON p.id = b.project_id \
                   WHERE p.organization_id = {org_id} AND r.action = 'approve') AS review_changes, \
           (SELECT setup_dismissed_at IS NOT NULL FROM organizations WHERE id = {org_id}) AS dismissed"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::Error::msg("no setup row"))?;
    let mut steps = Vec::new();
    for key in STEPS {
        steps.push((*key, row.try_get::<bool>(*key)?));
    }
    let next = steps.iter().find(|(_, done)| !done).map(|(key, _)| *key);
    let complete = steps.last().is_some_and(|(_, done)| *done);
    Ok(json!({
        "steps": steps.iter().map(|(key, done)| json!({ "key": key, "done": done })).collect::<Vec<_>>(),
        "next": next,
        "complete": complete,
        "dismissed": row.try_get::<Option<bool>>("dismissed")?.unwrap_or(false),
    }))
}

#[laravel::input]
#[validate(authenticated)]
pub struct SetupInput {
    dismissed: bool,
}

/// `POST /api/ui/orgs/{org}/setup` (admins): close the checklist, or open it again.
pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(org): Params<String>,
    Valid(p): Valid<SetupInput>,
) -> laravel::Result<Json<Value>> {
    let user_id = user.id;
    let row = db::query!(
        "SELECT o.id, m.role FROM organizations o \
         LEFT JOIN memberships m ON m.organization_id = o.id AND m.user_id = {user_id} WHERE o.slug = {org}"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::abort(404))?;
    let org_id: i64 = row.try_get("id")?;
    match row.try_get::<Option<String>>("role")?.as_deref().and_then(Role::parse) {
        Some(Role::Admin) => {}
        Some(_) => return Err(laravel::abort_with(403, "only admins can change the setup checklist")),
        None => return Err(laravel::abort(404)),
    }
    let dismissed = p.dismissed;
    db::query!(
        "UPDATE organizations SET setup_dismissed_at = CASE WHEN {dismissed} THEN now() END, updated_at = now() \
         WHERE id = {org_id}"
    )
    .update()
    .await?;
    Ok(Json(state(org_id, Some(user.pid)).await?))
}
