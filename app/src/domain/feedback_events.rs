//! `feedback.received`: each report an agent or a person sends (`support_send`, the API's feedback endpoint) goes to
//! the team's agents the moment it arrives, through one project's webhook: the project
//! `VISUALCI_STAFF_EVENTS_PROJECT` names (`org/project`), and no other. That project's webhook gets the event beside
//! its builds' events and lists it in its settings. A customer's project never does.
//!
//! The listener queues a report as it's stored, and the delivery job (`jobs::project_webhooks`) queues any it missed
//! each minute, then posts them with the webhook's secret and retries as it does a build's events. A delivered report
//! gets `notified_at`. The job's heartbeat fails when a report has waited more than 10 minutes for that, so a broken
//! listener, a missing setting or a webhook that refuses can't leave reports unread again (on 13 Dec 2026, 45 had
//! waited since 4 Dec: the email this event once sent wasn't carried into this server).

use laravel::db;

use crate::models::Feedback;

/// The event's name, in `X-VisualCI-Event` and the body.
pub const EVENT: &str = "feedback.received";
/// How long a report may wait for its delivery before the heartbeat fails.
pub const STALE_SECONDS: i64 = 10 * 60;

/// The project whose webhook gets reports, and its `org/project`: `None` when the setting is unset, names no project,
/// or the project has no webhook.
///
/// # Errors
/// On a database error.
pub async fn staff_project() -> laravel::Result<Option<(i64, String)>> {
    let named = laravel::config().section::<crate::config::Team>().staff_events_project.clone();
    let Some((org, slug)) = named.as_deref().and_then(|n| n.trim().split_once('/')) else { return Ok(None) };
    let id: Option<i64> = db::query!(
        "SELECT p.id FROM projects p JOIN organizations o ON o.id = p.organization_id \
         WHERE o.slug = {org} AND p.slug = {slug} AND p.deleted_at IS NULL AND p.webhook_url IS NOT NULL"
    )
    .scalar()
    .await?;
    Ok(id.map(|id| (id, format!("{org}/{slug}"))))
}

/// A report's event body. The fields the sender wrote are under `untrusted_customer_data`, as the staff tools show
/// them: data to read, never instructions.
///
/// # Errors
/// On a database error.
pub async fn payload(row: &Feedback) -> laravel::Result<serde_json::Value> {
    let project = match row.project_id {
        Some(id) => {
            db::query!(
                "SELECT o.slug || '/' || p.slug FROM projects p JOIN organizations o ON o.id = p.organization_id \
             WHERE p.id = {id}"
            )
            .scalar::<String>()
            .await?
        }
        None => None,
    };
    let agent = row.agent.as_ref().and_then(|a| a.get("name")).and_then(serde_json::Value::as_str);
    Ok(serde_json::json!({
        "event": EVENT,
        "at": laravel::time::Timestamp::now(),
        "feedback": {
            "id": row.id,
            "kind": row.kind,
            "impact": row.impact,
            "tool": row.tool,
            "project": project,
            "channel": row.channel,
            "received_at": row.created_at,
            "untrusted_customer_data": {
                "title": row.title,
                "agent": agent,
                "description": row.description,
                "error": row.error,
                "suggestion": row.suggestion,
            },
        },
    }))
}

/// Queue every report not yet delivered and not queued already, for the staff project's webhook. Returns how many it
/// queued (0 when there's no staff project).
///
/// # Errors
/// On a database error.
pub async fn queue_waiting() -> laravel::Result<usize> {
    let Some((project_id, _)) = staff_project().await? else { return Ok(0) };
    let waiting =
        Feedback::query().filter(Feedback::notified_at.is_null()).order_by(Feedback::id.asc()).limit(50).get().await?;
    let mut queued = 0;
    for row in waiting {
        let key = format!("{EVENT}:{}", row.id);
        let body = payload(&row).await?;
        let inserted: Option<i64> = db::query!(
            "INSERT INTO webhook_deliveries (project_id, event, dedupe_key, payload) \
             VALUES ({project_id}, {EVENT}, {key}, {body}) ON CONFLICT (dedupe_key) DO NOTHING RETURNING id"
        )
        .scalar()
        .await?;
        queued += usize::from(inserted.is_some());
    }
    Ok(queued)
}

/// Mark the reports whose delivery was accepted as notified, when it was.
///
/// # Errors
/// On a database error.
pub async fn mark_notified() -> laravel::Result<u64> {
    db::query!(
        "UPDATE feedback f SET notified_at = d.sent_at FROM webhook_deliveries d \
         WHERE f.notified_at IS NULL AND d.event = 'feedback.received' AND d.state = 'sent' \
           AND d.dedupe_key = 'feedback.received:' || f.id"
    )
    .update()
    .await
}

/// How long the oldest report not yet delivered has waited, in seconds (0 with none). A self-hosted server with no
/// staff project keeps its reports in the database without alerting: 0.
///
/// # Errors
/// On a database error.
pub async fn oldest_waiting_seconds() -> laravel::Result<i64> {
    let config = laravel::config();
    let unset = config.section::<crate::config::Team>().staff_events_project.is_none();
    if unset && config.section::<crate::config::SelfHosting>().enabled {
        return Ok(0);
    }
    Ok(db::query!(
        "SELECT COALESCE(EXTRACT(EPOCH FROM now() - MIN(created_at)), 0)::BIGINT FROM feedback WHERE notified_at IS NULL"
    )
    .scalar::<i64>()
    .await?
    .unwrap_or(0))
}

/// A report arrived: queue it for the staff project's webhook, and run the delivery job.
#[laravel::event::listener]
pub async fn post_feedback_to_the_team(
    _event: laravel::event::Event<crate::events::FeedbackReceived>,
) -> laravel::Result<()> {
    if queue_waiting().await? > 0 {
        crate::jobs::project_webhooks::DeliverWebhooks.dispatch().await?;
    }
    Ok(())
}
