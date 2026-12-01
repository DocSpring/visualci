//! Tells the team about a new piece of feedback: an email to `settings.email.team` (support@visualci.com, which lands
//! in DocSpring's Intercom), once. `/status` reports the oldest feedback not yet sent, so a stuck notifier alerts.

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{
    email,
    models::_entities::{feedback, organizations, projects, users},
    settings::Settings,
};

pub struct NotifyFeedbackWorker {
    pub ctx: AppContext,
}

#[derive(Deserialize, Debug, Serialize)]
pub struct NotifyFeedbackWorkerArgs {
    pub feedback_id: i64,
}

/// Queue the email for a new piece of feedback.
///
/// # Errors
/// When the job can't be queued.
pub async fn notify_later(ctx: &AppContext, feedback_id: i64) -> Result<()> {
    NotifyFeedbackWorker::perform_later(ctx, NotifyFeedbackWorkerArgs { feedback_id }).await?;
    Ok(())
}

/// Who sent it, for the email: the user's email, else the project as `org/project`.
async fn sender(db: &DatabaseConnection, f: &feedback::Model) -> Result<String> {
    if let Some(id) = f.user_id
        && let Some(u) = users::Entity::find_by_id(id).one(db).await?
    {
        return Ok(format!("{} <{}>", u.name, u.email));
    }
    if let Some(id) = f.project_id
        && let Some(p) = projects::Entity::find_by_id(id).one(db).await?
    {
        let org =
            organizations::Entity::find_by_id(p.organization_id).one(db).await?.map(|o| o.slug).unwrap_or_default();
        return Ok(format!("project {org}/{} (project token)", p.slug));
    }
    Ok(f.account.clone())
}

/// The email's text: every field that was sent.
pub fn body(f: &feedback::Model, from: &str, staff_url: &str) -> String {
    let mut lines = vec![
        format!("{} ({})", f.title, f.kind),
        String::new(),
        f.description.clone(),
        String::new(),
        format!(
            "From: {from}, over {}{}",
            f.channel,
            f.client.as_deref().map(|c| format!(" ({c})")).unwrap_or_default()
        ),
    ];
    let optional = [
        ("Impact", &f.impact),
        ("Task", &f.task),
        ("Tool", &f.tool),
        ("Error", &f.error),
        ("Suggestion", &f.suggestion),
        ("Session", &f.session),
    ];
    lines.extend(optional.iter().filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}: {v}"))));
    if let Some(ids) = f.request_ids.as_array().filter(|a| !a.is_empty()) {
        lines.push(format!("Request IDs: {}", ids.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if let Some(agent) = &f.agent {
        lines.push(format!("Agent: {agent}"));
    }
    lines.push(String::new());
    lines.push(format!("All feedback: {staff_url}"));
    lines.push(
        "Nobody replies to feedback through VisualCI; reply to the user by email if the team acts on it.".to_string(),
    );
    lines.join("\n")
}

/// Email the team about every piece of feedback not yet sent, oldest first, up to 20 at a time: a new one, and any an
/// earlier failure or a newly configured mailer left behind. Returns how many it sent.
///
/// # Errors
/// On a database error, or when Postmark refuses a message (the rest wait for the next run).
pub async fn notify_pending(ctx: &AppContext) -> Result<usize> {
    let settings = Settings::from_context(ctx)?;
    let Some(email_settings) = settings.email.as_ref() else { return Ok(0) };
    let db = &ctx.db;
    let pending = feedback::Entity::find()
        .filter(feedback::Column::NotifiedAt.is_null())
        .order_by_asc(feedback::Column::CreatedAt)
        .limit(20)
        .all(db)
        .await?;
    let staff_url = format!("{}/staff/feedback", settings.app_url());
    let mut sent = 0;
    for f in pending {
        let from = sender(db, &f).await?;
        let text = body(&f, &from, &staff_url);
        let subject = format!("VisualCI feedback: {}", f.title);
        // A person's request: replying from Intercom reaches them.
        let requester = match (f.kind.as_str(), f.user_id) {
            ("request", Some(id)) => users::Entity::find_by_id(id).one(db).await?.map(|u| u.email),
            _ => None,
        };
        let message =
            email::Message { to: &email_settings.team, subject: &subject, text: &text, reply_to: requester.as_deref() };
        email::send(email_settings, &message).await?;
        let mut a = f.into_active_model();
        a.notified_at = Set(Some(chrono::Utc::now().into()));
        a.update(db).await?;
        sent += 1;
    }
    Ok(sent)
}

#[async_trait]
impl BackgroundWorker<NotifyFeedbackWorkerArgs> for NotifyFeedbackWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: NotifyFeedbackWorkerArgs) -> Result<()> {
        let sent = notify_pending(&self.ctx).await?;
        tracing::info!(feedback_id = args.feedback_id, sent, "feedback notifications");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_email_carries_every_field_that_was_sent() {
        let f: super::feedback::Model = serde_json::from_value(serde_json::json!({
            "id": 1, "pid": "00000000-0000-0000-0000-000000000001", "user_id": null, "project_id": null,
            "account": "user:1", "title": "Upload is slow", "kind": "bug", "description": "It took a minute.",
            "impact": "friction", "task": null, "request_ids": ["req_1"], "tool": "upload_snapshots", "error": null,
            "suggestion": null, "category": null, "source": "agent", "session": null, "agent": null,
            "idempotency_key": null, "channel": "mcp", "client": "claude-code", "notified_at": null,
            "created_at": "2026-12-01T00:00:00+00:00", "updated_at": "2026-12-01T00:00:00+00:00",
        }))
        .unwrap();
        let text = super::body(&f, "A <a@example.com>", "https://app.visualci.com/staff/feedback");
        for part in [
            "Upload is slow (bug)",
            "It took a minute.",
            "From: A <a@example.com>, over mcp (claude-code)",
            "Impact: friction",
            "Tool: upload_snapshots",
            "Request IDs: req_1",
            "https://app.visualci.com/staff/feedback",
        ] {
            assert!(text.contains(part), "{part} missing from:\n{text}");
        }
        assert!(!text.contains("Error:"), "unsent fields are left out");
    }
}
