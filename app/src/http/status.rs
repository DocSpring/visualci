//! `GET /status`: the deployed commit and how the background work is keeping up, for uptime checks and alerts (each
//! number has a threshold in Gatus). The data side's numbers; subdomains' (emails, sign-up notices, forge syncs) join
//! them in the same answer.

use axum::Json;
use laravel::db;
use serde_json::{Value, json};

/// The commit this build of the app came from (`BUILD_SHA` at compile time).
pub const COMMIT: &str = match option_env!("BUILD_SHA") {
    Some(sha) => sha,
    None => "dev",
};

/// How long one process reuses its answer: `/status` is anonymous and its query counts rows across several tables, so
/// a flood of requests runs it at most once per this many seconds per process instead of once each. Gatus polls every
/// minute. Not under `APP_ENV=testing`, whose tests change rows and read the numbers again at once.
const REUSE_SECONDS: u64 = 10;

/// How long a failed query is remembered: a database that hangs or fails is asked at most this often per process,
/// and requests meanwhile get the 503 at once.
const FAILURE_SECONDS: u64 = 2;

/// The last answer and when, the last failure's time, and whether a request is asking the database now. The lock is
/// held only to read or write these, never across the query.
#[derive(Default)]
struct Reused {
    answer: Option<(std::time::Instant, Value)>,
    failed: Option<std::time::Instant>,
    asking: bool,
}

fn reused() -> std::sync::MutexGuard<'static, Reused> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<Reused>> = std::sync::OnceLock::new();
    LAST.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// [`numbers`], reused for [`REUSE_SECONDS`]: while one request asks the database, others get the last answer (or
/// ask too, before there is one). A failure is reused for [`FAILURE_SECONDS`]. The live stream fields are this
/// process's own and always fresh.
async fn cached() -> laravel::Result<Value> {
    use std::time::{Duration, Instant};
    if matches!(laravel::config().app.env, laravel::config::app::Environment::Testing) {
        return numbers().await.map(|Json(v)| v);
    }
    let reuse = {
        let mut r = reused();
        match (&r.answer, r.failed) {
            (Some((at, body)), _) if at.elapsed() < Duration::from_secs(REUSE_SECONDS) => Some(Ok(body.clone())),
            (_, Some(at)) if at.elapsed() < Duration::from_secs(FAILURE_SECONDS) => {
                Some(Err(laravel::Error::msg("the database didn't answer a moment ago")))
            }
            (Some((_, body)), _) if r.asking => Some(Ok(body.clone())),
            _ => {
                r.asking = true;
                None
            }
        }
    };
    let mut body = match reuse {
        Some(answer) => answer?,
        None => {
            let asked = numbers().await;
            let mut r = reused();
            r.asking = false;
            match asked {
                Ok(Json(body)) => {
                    r.answer = Some((Instant::now(), body.clone()));
                    r.failed = None;
                    body
                }
                Err(e) => {
                    r.failed = Some(Instant::now());
                    return Err(e);
                }
            }
        }
    };
    body["live_streams_open"] = json!(super::live::STREAMS.open());
    body["live_listener"] = json!(crate::live::listener_state());
    Ok(body)
}

pub async fn status() -> axum::response::Response {
    use axum::response::IntoResponse;
    match cached().await.map(Json) {
        Ok(body) => body.into_response(),
        // Every connection busy, or the database down: a fast 503 that Gatus alerts on, never a hang.
        Err(e) => {
            tracing::error!(error = %e, "status: the database didn't answer");
            let mut response = (
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "ok": false, "commit": COMMIT, "database": if super::busy(&e) { "busy" } else { "error" } })),
            )
                .into_response();
            response.headers_mut().insert(axum::http::header::RETRY_AFTER, super::RETRY_AFTER_SECONDS.into());
            response
        }
    }
}

async fn numbers() -> laravel::Result<Json<Value>> {
    let row = db::query!(
        "SELECT \
           (SELECT COUNT(*) FROM renders WHERE state = 'queued')::BIGINT AS renders_queued, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(created_at)) FROM renders \
             WHERE state IN ('queued', 'rendering')), 0)::BIGINT AS oldest_render_seconds, \
           (SELECT COUNT(*) FROM builds WHERE state = 'processing')::BIGINT AS builds_processing, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(finalized_at)) FROM builds WHERE state = 'processing'), 0)::BIGINT \
             AS oldest_processing_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MAX(updated_at)) FROM renders WHERE state = 'done'), -1)::BIGINT \
             AS last_render_seconds_ago, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(GREATEST(b.updated_at, COALESCE((SELECT MAX(s.updated_at) \
             FROM snapshots s WHERE s.build_id = b.id), b.created_at)))) FROM builds b WHERE b.state = 'receiving'), 0)::BIGINT \
             AS oldest_receiving_seconds, \
           (SELECT COUNT(*) FROM build_groups g WHERE g.source_build_id IS NOT NULL AND NOT EXISTS ( \
             SELECT 1 FROM snapshots s WHERE s.build_id = g.source_build_id AND s.group_key = g.key))::BIGINT \
             AS empty_groups, \
           (SELECT COUNT(*) FROM gallery_purge_failures WHERE created_at > now() - interval '7 days')::BIGINT \
             AS gallery_purges_failed, \
           (SELECT COUNT(*) FROM failed_jobs WHERE failed_at > now() - interval '24 hours' \
             AND (payload LIKE '%forge.check%' OR payload LIKE '%forge.pr_comment%'))::BIGINT AS forge_posts_failed, \
           (SELECT COUNT(*) FROM jobs WHERE attempts >= 3 \
             AND (payload LIKE '%forge.check%' OR payload LIKE '%forge.pr_comment%'))::BIGINT AS forge_posts_retrying, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(synced_at)) FROM memberships \
             WHERE source = 'github' AND synced_at IS NOT NULL), 0)::BIGINT AS oldest_forge_sync_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(updated_at)) FROM repository_imports \
             WHERE finished_at IS NULL), 0)::BIGINT AS stalled_repository_import_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(queued_at)) FROM access_rechecks), 0)::BIGINT \
             AS oldest_access_recheck_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(received_at)) FROM deferred_webhooks), 0)::BIGINT \
             AS oldest_deferred_webhook_seconds"
    )
    .select_one()
    .await?
    .ok_or_else(|| laravel::Error::msg("no status row"))?;
    let get = |k: &str| -> laravel::Result<i64> { row.try_get::<i64>(k) };
    Ok(Json(json!({
        "ok": true,
        "commit": COMMIT,
        "renders_queued": get("renders_queued")?,
        "oldest_render_seconds": get("oldest_render_seconds")?,
        "builds_processing": get("builds_processing")?,
        // The builds sweep (every five minutes) runs a build again after 10 minutes without progress and fails it
        // after 6 hours: past that, the sweep has stopped.
        "oldest_processing_seconds": get("oldest_processing_seconds")?,
        "last_render_seconds_ago": get("last_render_seconds_ago")?,
        // A build left receiving: the sweep fails it after an hour without uploads, so past two hours it has stopped.
        "oldest_receiving_seconds": get("oldest_receiving_seconds")?,
        // Groups a build reads from another build that has no rows for them (`groups:check`): always 0.
        "empty_groups": get("empty_groups")?,
        // Gallery purges that used up their retries in the last week: Cloudflare may serve stale screenshots.
        "gallery_purges_failed": get("gallery_purges_failed")?,
        // Checks and pull request comments the forge refused until they used up their retries, in the last day: a pull
        // request then waits for a VisualCI check that never comes. Always 0 (3 Dec 2026: GitHub refused every check
        // waiting for review for hours, and nothing alerted).
        "forge_posts_failed": get("forge_posts_failed")?,
        // Posts on their third try or later, still retrying: a refusal that's about to become a failure.
        "forge_posts_retrying": get("forge_posts_retrying")?,
        // The longest any GitHub-derived membership has gone unchecked: subdomains' hourly forge sync keeps it under an
        // hour. With the scheduler down, this, the receiving and processing ages are what still alert.
        "oldest_forge_sync_seconds": get("oldest_forge_sync_seconds")?,
        // This process's live update streams (the pages' and the CLI's `--wait`), and its LISTEN connection: `stale` when
        // its probes stopped coming back for three minutes, so open pages and waits hear nothing (they then poll only
        // on a reconnection). `idle` until the first stream starts it.
        "live_streams_open": super::live::STREAMS.open(),
        "live_listener": crate::live::listener_state(),
        // The longest an unfinished pick of repositories has gone without progress: its job saves after each repository
        // (a few seconds), so past a few minutes the queue has stopped or the job died.
        "stalled_repository_import_seconds": get("stalled_repository_import_seconds")?,
        // The longest anyone a webhook queued for an access recheck has waited: the debounced run takes them within
        // about 2 minutes, and the hourly forge sync anyway, so past an hour and a bit both have stopped.
        "oldest_access_recheck_seconds": get("oldest_access_recheck_seconds")?,
        // The longest a GitHub delivery kept over its installation's rate limit has waited: the drain (every minute)
        // acts on them at the allowed rate, so past ten minutes it has stopped or the installation is flooding.
        "oldest_deferred_webhook_seconds": get("oldest_deferred_webhook_seconds")?,
    })))
}
