//! The "Set up VisualCI" checklist: each step ticks itself from what has actually happened, with no "mark done".

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};
use serde::Serialize;

/// The steps, in order.
pub const STEPS: &[&str] = &["connect_agent", "create_project", "install_github_app", "add_to_ci", "review_changes"];

#[derive(Clone, Debug, Serialize)]
pub struct Setup {
    /// Each step's key and whether it's done.
    pub steps: Vec<Step>,
    /// The first step not done yet; None once every step is.
    pub next: Option<&'static str>,
    /// A build has been reviewed: the checklist is finished.
    pub complete: bool,
    /// Someone closed the checklist (it reopens from the organization page).
    pub dismissed: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Step {
    pub key: &'static str,
    pub done: bool,
}

/// The checklist for an organization, as seen by `user_pid` (a connected agent is per person: an MCP sign-in or a
/// personal access token that has been used).
///
/// # Errors
/// On a database error.
pub async fn state(
    db: &DatabaseConnection,
    org: &super::organizations::Model,
    user_pid: Option<uuid::Uuid>,
) -> ModelResult<Setup> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT \
               EXISTS (SELECT 1 FROM oauth_tokens t WHERE t.subject = $2) \
                 OR EXISTS (SELECT 1 FROM user_tokens ut JOIN users u ON u.id = ut.user_id \
                            WHERE u.pid::TEXT = $2 AND ut.last_used_at IS NOT NULL) AS connect_agent, \
               EXISTS (SELECT 1 FROM projects WHERE organization_id = $1) AS create_project, \
               EXISTS (SELECT 1 FROM projects WHERE organization_id = $1 AND github_installation_id IS NOT NULL) \
                 AS install_github_app, \
               EXISTS (SELECT 1 FROM builds b JOIN projects p ON p.id = b.project_id \
                       WHERE p.organization_id = $1 AND b.mode = 'ci') AS add_to_ci, \
               EXISTS (SELECT 1 FROM reviews r JOIN builds b ON b.id = r.build_id JOIN projects p ON p.id = b.project_id \
                       WHERE p.organization_id = $1 AND r.action = 'approve') AS review_changes",
            [org.id.into(), user_pid.map(|p| p.to_string()).unwrap_or_default().into()],
        ))
        .await?
        .ok_or_else(|| ModelError::Message("no setup row".into()))?;
    let mut steps = Vec::new();
    for key in STEPS {
        steps.push(Step { key, done: row.try_get::<bool>("", key)? });
    }
    let next = steps.iter().find(|s| !s.done).map(|s| s.key);
    let complete = steps.last().is_some_and(|s| s.done);
    Ok(Setup { steps, next, complete, dismissed: org.setup_dismissed_at.is_some() })
}
