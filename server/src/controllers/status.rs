//! `/status`: whether work is getting done, for uptime checks (Gatus). A renderer or worker that is up but stuck
//! shows here as an old queued render or a build stuck processing; the check alerts on the ages, not on liveness.
//! `commit` is the git commit the running server was built from: what's deployed, in one request.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

#[debug_handler]
async fn status(State(ctx): State<AppContext>) -> Result<Response> {
    let email = crate::settings::Settings::from_context(&ctx)?.email.is_some();
    let row = ctx
        .db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT \
               (SELECT COUNT(*) FROM renders WHERE state = 'queued')::BIGINT AS renders_queued, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(created_at)) FROM renders WHERE state IN ('queued', 'rendering')), 0)::BIGINT AS oldest_render_seconds, \
               (SELECT COUNT(*) FROM builds WHERE state = 'processing')::BIGINT AS builds_processing, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(finalized_at)) FROM builds WHERE state = 'processing'), 0)::BIGINT AS oldest_processing_seconds, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MAX(updated_at)) FROM renders WHERE state = 'done'), -1)::BIGINT AS last_render_seconds_ago, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(created_at)) FROM feedback WHERE notified_at IS NULL), 0)::BIGINT AS oldest_unnotified_feedback_seconds, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(created_at) - interval '10 minutes') FROM users \
                 WHERE signup_notified_at IS NULL AND created_at < now() - interval '10 minutes'), 0)::BIGINT AS oldest_unnotified_signup_seconds, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(synced_at)) FROM memberships WHERE synced_at IS NOT NULL), 0)::BIGINT AS oldest_forge_sync_seconds, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(GREATEST(b.updated_at, COALESCE((SELECT MAX(s.updated_at) \
                 FROM snapshots s WHERE s.build_id = b.id), b.created_at)))) FROM builds b WHERE b.state = 'receiving'), 0)::BIGINT \
                 AS oldest_receiving_seconds, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(created_at)) FROM emails WHERE state = 'pending'), 0)::BIGINT \
                 AS oldest_unsent_email_seconds, \
               (SELECT COUNT(*) FROM emails WHERE state = 'failed' AND updated_at > now() - interval '1 day')::BIGINT \
                 AS emails_failed_today"
                .to_string(),
        ))
        .await?
        .ok_or_else(|| Error::string("no status row"))?;
    let get = |k: &str| -> Result<i64> { Ok(row.try_get::<i64>("", k)?) };
    format::json(serde_json::json!({
        "ok": true,
        "commit": crate::app::COMMIT,
        "renders_queued": get("renders_queued")?,
        "oldest_render_seconds": get("oldest_render_seconds")?,
        "builds_processing": get("builds_processing")?,
        "oldest_processing_seconds": get("oldest_processing_seconds")?,
        "last_render_seconds_ago": get("last_render_seconds_ago")?,
        // Feedback the team hasn't been emailed about yet; 0 when email isn't set up, since then nothing is sent.
        "oldest_unnotified_feedback_seconds": if email { get("oldest_unnotified_feedback_seconds")? } else { 0 },
        // A sign-up the team wasn't emailed about, counted from when it should have gone (ten minutes after sign-up).
        "oldest_unnotified_signup_seconds": if email { get("oldest_unnotified_signup_seconds")? } else { 0 },
        // The longest any forge-derived membership has gone unchecked; the hourly forge:sync keeps it under an hour.
        "oldest_forge_sync_seconds": get("oldest_forge_sync_seconds")?,
        // A build left receiving: builds:expire fails it after an hour without uploads, so past two hours the sweep
        // has stopped.
        "oldest_receiving_seconds": get("oldest_receiving_seconds")?,
        // Customer emails (low credits, billing, security) waiting to go: each is tried at once and again by the
        // ten-minute builds:expire sweep, so anything past half an hour means sending is broken. 0 without email.
        "oldest_unsent_email_seconds": if email { get("oldest_unsent_email_seconds")? } else { 0 },
        // Emails given up on after five attempts in the last day.
        "emails_failed_today": get("emails_failed_today")?,
    }))
}

pub fn routes() -> Routes {
    Routes::new().add("/status", get(status))
}
