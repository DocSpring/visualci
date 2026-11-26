//! `/status`: whether work is getting done, for uptime checks (Gatus). A renderer or worker that is up but stuck
//! shows here as an old queued render or a build stuck processing; the check alerts on the ages, not on liveness.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};

#[debug_handler]
async fn status(State(ctx): State<AppContext>) -> Result<Response> {
    let row = ctx
        .db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT \
               (SELECT COUNT(*) FROM renders WHERE state = 'queued')::BIGINT AS renders_queued, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(created_at)) FROM renders WHERE state IN ('queued', 'rendering')), 0)::BIGINT AS oldest_render_seconds, \
               (SELECT COUNT(*) FROM builds WHERE state = 'processing')::BIGINT AS builds_processing, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(finalized_at)) FROM builds WHERE state = 'processing'), 0)::BIGINT AS oldest_processing_seconds, \
               COALESCE((SELECT EXTRACT(EPOCH FROM now() - MAX(updated_at)) FROM renders WHERE state = 'done'), -1)::BIGINT AS last_render_seconds_ago"
                .to_string(),
        ))
        .await?
        .ok_or_else(|| Error::string("no status row"))?;
    let get = |k: &str| -> Result<i64> { Ok(row.try_get::<i64>("", k)?) };
    format::json(serde_json::json!({
        "ok": true,
        "renders_queued": get("renders_queued")?,
        "oldest_render_seconds": get("oldest_render_seconds")?,
        "builds_processing": get("builds_processing")?,
        "oldest_processing_seconds": get("oldest_processing_seconds")?,
        "last_render_seconds_ago": get("last_render_seconds_ago")?,
    }))
}

pub fn routes() -> Routes {
    Routes::new().add("/status", get(status))
}
