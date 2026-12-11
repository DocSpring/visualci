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
/// How long one request asking the database stops others asking too (they get the last answer meanwhile): past it,
/// the request is taken to have died (a timeout, a client gone), and the next one asks.
const ASKING_SECONDS: u64 = 15;
/// The oldest answer ever given: past it a request asks the database itself, whoever else is asking.
const OLDEST_SECONDS: u64 = 60;

/// The last answer and when, the last failure's time, and since when a request has been asking the database. The lock
/// is held only to read or write these, never across the query.
#[derive(Default)]
struct Reused {
    answer: Option<(std::time::Instant, Value)>,
    failed: Option<std::time::Instant>,
    asking_since: Option<std::time::Instant>,
}

fn reused() -> std::sync::MutexGuard<'static, Reused> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<Reused>> = std::sync::OnceLock::new();
    LAST.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Clears `asking_since` however the asking request ends, its future dropped (a timeout, a client gone) included.
struct Asking;

impl Drop for Asking {
    fn drop(&mut self) {
        reused().asking_since = None;
    }
}

/// What a `/status` request does: reuse the last answer, give the last failure, or ask the database (then marked as
/// asking since `now`).
#[derive(Debug, PartialEq)]
enum Decision {
    Reuse(Value),
    Failed,
    Ask,
}

fn decide(r: &mut Reused, now: std::time::Instant) -> Decision {
    use std::time::Duration;
    let age = |at: std::time::Instant| now.saturating_duration_since(at);
    let asking = r.asking_since.is_some_and(|at| age(at) < Duration::from_secs(ASKING_SECONDS));
    match (&r.answer, r.failed) {
        (Some((at, body)), _) if age(*at) < Duration::from_secs(REUSE_SECONDS) => Decision::Reuse(body.clone()),
        (_, Some(at)) if age(at) < Duration::from_secs(FAILURE_SECONDS) => Decision::Failed,
        (Some((at, body)), _) if asking && age(*at) < Duration::from_secs(OLDEST_SECONDS) => {
            Decision::Reuse(body.clone())
        }
        _ => {
            r.asking_since = Some(now);
            Decision::Ask
        }
    }
}

/// [`numbers`], reused for [`REUSE_SECONDS`]: while one request asks the database (for at most [`ASKING_SECONDS`]),
/// others get the last answer, never one older than [`OLDEST_SECONDS`]. A failure is reused for [`FAILURE_SECONDS`].
/// The cache-store numbers ([`add_oauth_numbers`]) are read with the database's and reused with them, so anonymous
/// requests don't each read the store. The live stream fields are this process's own and always fresh.
async fn cached() -> laravel::Result<Value> {
    use std::time::Instant;
    if matches!(laravel::config().app.env, laravel::config::app::Environment::Testing) {
        let mut body = numbers().await.map(|Json(v)| v)?;
        add_oauth_numbers(&mut body).await;
        return Ok(body);
    }
    let reuse = match decide(&mut reused(), Instant::now()) {
        Decision::Reuse(body) => Some(Ok(body)),
        Decision::Failed => Some(Err(laravel::Error::msg("the database didn't answer a moment ago"))),
        Decision::Ask => None,
    };
    let mut body = match reuse {
        Some(answer) => answer?,
        None => {
            let guard = Asking;
            let asked = match numbers().await {
                Ok(Json(mut body)) => {
                    add_oauth_numbers(&mut body).await;
                    Ok(body)
                }
                Err(e) => Err(e),
            };
            let mut r = reused();
            match asked {
                Ok(body) => {
                    r.answer = Some((Instant::now(), body.clone()));
                    r.failed = None;
                    drop(r);
                    drop(guard);
                    body
                }
                Err(e) => {
                    r.failed = Some(Instant::now());
                    drop(r);
                    drop(guard);
                    return Err(e);
                }
            }
        }
    };
    body["live_streams_open"] = json!(super::live::STREAMS.open());
    body["live_listener"] = json!(crate::live::listener_state());
    Ok(body)
}

/// Numbers read from the cache store (reused with the database's for [`REUSE_SECONDS`]): GitHub's hook addresses' age,
/// the forges whose webhook addresses look changed (`webhook_addresses_suspect`), OAuth registrations refused in the
/// last hour (any limit: an alert means a flood, or a platform outgrowing its allowance), how much of each known
/// platform's pool for unverified addresses is used today, and how old OpenAI's published egress ranges are (`-1` when
/// never read).
async fn add_oauth_numbers(body: &mut Value) {
    body["github_hook_addresses_seconds"] = json!(hook_addresses_age().await);
    body["webhook_addresses_suspect"] = json!(crate::forge::webhook_senders::suspect().await);
    body["oauth_registrations_refused_last_hour"] = json!(crate::auth::oauth::refused_last_hour().await);
    if let Some(limits) = laravel::config().get::<crate::config::Limits>() {
        body["oauth_platform_unverified_used_today"] =
            Value::Object(crate::auth::oauth::platform_unverified_used(limits).await);
    }
    body["platform_addresses_seconds"] = json!(crate::auth::platforms::openai_age_seconds().await.unwrap_or(-1));
}

/// How long ago GitHub's webhook addresses were read (`-1` when never): the hourly refresh keeps it under an hour.
async fn hook_addresses_age() -> i64 {
    match laravel::cache::get::<i64>("github:hook-addresses-at").await {
        Ok(Some(at)) => laravel::now().timestamp().as_second() - at,
        _ => -1,
    }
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
    let purge_after = crate::domain::project_deletion::PURGE_AFTER_DAYS;
    // A subset build waits for the branch's previous build only this long (`reruns::waits_for_previous`).
    let wait_previous = crate::domain::reruns::WAIT_FOR_PREVIOUS_MINUTES;
    // Each processing build of a live project: what it waits for, if anything, and since when it has been processing
    // on its own (the latest of its finalize, its last restart, its base's finishing, its renders' finishing and its
    // wait for the previous build ending), so a build that waited counts from the end of its wait.
    let row = db::query!(
        "WITH processing AS (SELECT \
           COALESCE(w.state IN ('receiving', 'processing'), false) AS for_base, \
           COALESCE(rw.pending, false) AS for_renders, \
           COALESCE(pq.active, false) AND COALESCE(b.finalized_at, b.created_at) \
             > now() - make_interval(mins => {wait_previous}) AS for_previous, \
           COALESCE(w.state IN ('receiving', 'processing'), false) OR COALESCE(rw.pending, false) \
             OR (COALESCE(pq.active, false) AND COALESCE(b.finalized_at, b.created_at) \
               > now() - make_interval(mins => {wait_previous})) AS waits, \
           GREATEST(b.finalized_at, b.waited_until, w.completed_at, rw.done_at, \
             CASE WHEN pq.active THEN COALESCE(b.finalized_at, b.created_at) + make_interval(mins => {wait_previous}) \
               WHEN pq.done_at IS NOT NULL \
                 THEN LEAST(pq.done_at, COALESCE(b.finalized_at, b.created_at) + make_interval(mins => {wait_previous})) \
             END) AS since \
         FROM builds b JOIN projects p ON p.id = b.project_id \
         LEFT JOIN builds w ON w.id = b.waiting_for_build_id \
         LEFT JOIN LATERAL (SELECT bool_or(r.state IN ('queued', 'rendering', 'verifying')) AS pending, \
             MAX(COALESCE(r.completed_at, r.updated_at)) FILTER (WHERE r.state IN ('done', 'failed')) AS done_at \
           FROM snapshots s JOIN renders r ON r.id = s.render_id WHERE s.build_id = b.id) rw ON true \
         LEFT JOIN LATERAL (SELECT bool_or(q.state IN ('receiving', 'processing')) AS active, \
             MAX(q.completed_at) AS done_at \
           FROM builds q WHERE b.subset AND b.mode = 'ci' AND q.project_id = b.project_id AND q.name = b.name \
             AND q.environment = b.environment AND q.branch = b.branch AND q.mode = 'ci' AND q.id < b.id) pq ON true \
         WHERE b.state = 'processing' AND p.deleted_at IS NULL) \
         SELECT \
           (SELECT COUNT(*) FROM renders WHERE state = 'queued')::BIGINT AS renders_queued, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(r.created_at)) FROM renders r \
             WHERE r.state IN ('queued', 'rendering', 'verifying') \
               AND NOT EXISTS (SELECT 1 FROM projects p WHERE p.id = r.project_id AND p.deleted_at IS NOT NULL)), 0)::BIGINT \
             AS oldest_render_seconds, \
           (SELECT COUNT(*) FROM processing WHERE NOT waits)::BIGINT AS builds_processing, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(since)) FROM processing WHERE NOT waits), 0)::BIGINT \
             AS oldest_processing_seconds, \
           (SELECT COUNT(*) FROM processing WHERE for_renders)::BIGINT AS builds_waiting_for_renders, \
           (SELECT COUNT(*) FROM processing WHERE for_previous)::BIGINT AS builds_waiting_for_previous, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - GREATEST(MIN(q.created_at), \
               (SELECT MAX(d.completed_at) FROM renders d WHERE d.state IN ('done', 'failed')))) \
             FROM renders q WHERE q.state = 'queued' \
               AND NOT EXISTS (SELECT 1 FROM projects p WHERE p.id = q.project_id AND p.deleted_at IS NOT NULL) \
             HAVING COUNT(*) > 0), 0)::BIGINT AS render_stall_seconds, \
           (SELECT COUNT(*) FROM builds b JOIN projects p ON p.id = b.project_id \
             JOIN builds w ON w.id = b.waiting_for_build_id AND w.state IN ('receiving', 'processing') \
             WHERE b.state = 'processing' AND p.deleted_at IS NULL)::BIGINT AS builds_waiting_for_base, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(COALESCE(b.finalized_at, b.created_at))) FROM builds b \
             JOIN projects p ON p.id = b.project_id \
             JOIN builds w ON w.id = b.waiting_for_build_id AND w.state IN ('receiving', 'processing') \
             WHERE b.state = 'processing' AND p.deleted_at IS NULL), 0)::BIGINT AS oldest_waiting_for_base_seconds, \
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
           (SELECT COUNT(*) FROM failed_jobs \
             WHERE payload LIKE '%forge.check%' OR payload LIKE '%forge.pr_comment%')::BIGINT AS forge_posts_failed, \
           (SELECT COUNT(*) FROM jobs WHERE attempts >= 3 \
             AND (payload LIKE '%forge.check%' OR payload LIKE '%forge.pr_comment%'))::BIGINT AS forge_posts_retrying, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(synced_at)) FROM memberships \
             WHERE source = 'github' AND synced_at IS NOT NULL), 0)::BIGINT AS oldest_forge_sync_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(COALESCE(repository_checked_at, created_at))) FROM projects \
             WHERE (forge = 'github' OR forge IS NULL) AND deleted_at IS NULL AND repository_url IS NOT NULL \
               AND repository_check_failed_since IS NULL), 0)::BIGINT AS oldest_repository_check_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(repository_check_failed_since)) FROM projects \
             WHERE deleted_at IS NULL), 0)::BIGINT AS oldest_repository_check_failure_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(updated_at)) FROM repository_imports \
             WHERE finished_at IS NULL), 0)::BIGINT AS stalled_repository_import_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(queued_at)) FROM access_rechecks), 0)::BIGINT \
             AS oldest_access_recheck_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(received_at)) FROM deferred_webhooks), 0)::BIGINT \
             AS oldest_deferred_webhook_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(github_sync_requested_at)) FROM users \
             WHERE (github_synced_at IS NULL OR github_synced_at < github_sync_requested_at) \
               AND github_sync_requested_at > now() - interval '15 minutes'), 0)::BIGINT \
             AS oldest_sign_in_sync_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(CASE WHEN reserved_at IS NULL THEN available_at \
               ELSE reserved_at + interval '60 seconds' END)) FROM jobs \
             WHERE queue = 'bundles' AND ((reserved_at IS NULL AND available_at <= now()) \
               OR reserved_at <= now() - interval '60 seconds')), 0)::BIGINT AS oldest_bundle_unpack_seconds, \
           COALESCE((SELECT EXTRACT(EPOCH FROM now() - MIN(deleted_at)) FROM projects \
             WHERE deleted_at IS NOT NULL), 0)::BIGINT AS oldest_deleted_project_unpurged_seconds, \
           COALESCE((SELECT GREATEST(EXTRACT(EPOCH FROM now() - MIN(deleted_at) - make_interval(days => {purge_after})), 0) \
             FROM projects WHERE deleted_at IS NOT NULL), 0)::BIGINT AS deleted_project_purge_overdue_seconds"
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
        // How long a live project's queued renders have waited with none finishing: since the later of the last
        // render finished (done or failed) and the oldest one queued; 0 with none queued. A backlog the renderers are
        // working through keeps it near a render's few seconds, so it pages when renders stop finishing (the renderers
        // or their verify jobs). A render never claimed while others finish shows only in oldest_render_seconds, whose
        // alert's threshold is higher since a backlog raises it too.
        "render_stall_seconds": get("render_stall_seconds")?,
        "builds_processing": get("builds_processing")?,
        // The builds sweep (every minute) runs a build again 3 minutes after its last progress once nothing holds it, and fails it
        // after 6 hours: past that, the sweep has stopped.
        // Builds waiting for their base branch's build of the suite (`processing::merges::wait_for_base`) are left out
        // of both: a slow CI run on main holds its pull requests' builds for as long as it takes, which is expected.
        // Once one stops waiting, its age counts from then (its base's finishing), not from its finalize.
        "oldest_processing_seconds": get("oldest_processing_seconds")?,
        // Pull request builds waiting for their base branch's build, and the longest one has waited (since its own
        // finalize). One stops waiting an hour after it came in and the sweep runs it again within 3 minutes, so past
        // 75 minutes the sweep or the scheduler has stopped. A stuck base build shows in the receiving and processing ages.
        "builds_waiting_for_base": get("builds_waiting_for_base")?,
        "oldest_waiting_for_base_seconds": get("oldest_waiting_for_base_seconds")?,
        // Builds waiting for their own renders, or (a CI subset build, `reruns::waits_for_previous`) for the branch's
        // previous build of the suite: left out of builds_processing and oldest_processing_seconds, like those waiting
        // for their base. A burst of renders holds its builds for as long as the renderers take (9 Dec 2026: an
        // outreach replay's 757 renders held three builds 27 minutes and paged); a stuck render shows in
        // render_stall_seconds and oldest_render_seconds, and a stuck previous build in its own processing or receiving
        // age. Once a build stops waiting, its age counts from then: its renders' finishing, or the previous build's
        // finishing or the wait's 30 minutes running out. The previous build is approximated as any earlier
        // unfinished CI build of the suite on the branch, so a wrong guess hides a build 30 minutes at most.
        "builds_waiting_for_renders": get("builds_waiting_for_renders")?,
        "builds_waiting_for_previous": get("builds_waiting_for_previous")?,
        "last_render_seconds_ago": get("last_render_seconds_ago")?,
        // A build left receiving: the sweep fails it after an hour without uploads, so past two hours it has stopped.
        "oldest_receiving_seconds": get("oldest_receiving_seconds")?,
        // Groups a build reads from another build that has no rows for them (`groups:check`): always 0.
        "empty_groups": get("empty_groups")?,
        // Gallery purges that used up their retries in the last week: Cloudflare may serve stale screenshots.
        "gallery_purges_failed": get("gallery_purges_failed")?,
        // Checks and pull request comments the forge refused until they used up their retries, still in failed_jobs: a
        // pull request then waits for a VisualCI check that never comes. Always 0 (3 Dec 2026: GitHub refused every check
        // waiting for review for hours, and nothing alerted). It clears when the job is retried or forgotten, not after a
        // time, so the check stays red until someone deals with it and goes green once they have (5 Dec 2026: an hour's
        // window, sc-9145, kept it red after the failure was handled). A new failure while it's red still alerts through
        // the metrics (visualci_forge_posts_failed_24h's rise).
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
        // The longest a GitHub sign-in's listing of its repositories has waited (`sign_in_sync`), among those asked for in
        // the last 15 minutes: the `sign-in` queue's worker takes it within a second or two and it gives up after 45 s,
        // so past two minutes that worker has stopped and people signing in wait for repositories that never come. (A
        // listing whose run was killed counts for 15 minutes, then not, so one lost job doesn't alert for good.)
        "oldest_sign_in_sync_seconds": get("oldest_sign_in_sync_seconds")?,
        // The longest a linked GitHub repository has gone without its daily check (`forge::sync::recheck_due`: its
        // visibility, licence and default branch), counted from the project's creation when it was never checked. The
        // hourly sync checks each about once a day, so past two days the checks aren't keeping up with what's due.
        // Repositories whose check keeps erroring count in the next field instead.
        "oldest_repository_check_seconds": get("oldest_repository_check_seconds")?,
        // How long the longest-failing repository's daily check has errored (GitHub down for it, the App's access
        // gone): past two days it needs a look. The logs name it ("couldn't check a project's repository"); this page is
        // public, so it gives only the age.
        "oldest_repository_check_failure_seconds": get("oldest_repository_check_failure_seconds")?,
        // The longest an unpack job has waited on the `bundles` queue with no worker taking it: worker-bundles takes
        // each in turn, a few minutes at most, so past 10 minutes it has stopped or fallen far behind, and the builds
        // sending bundles wait. Measured on the queue, not the bundle, because the bundles sweep touches a waiting
        // bundle every 10 minutes and would hide a dead worker (each redispatch is one more job on the same queue). A
        // job whose worker died mid-run counts from when its 60-second lease lapsed, as the queue then hands it out.
        "oldest_bundle_unpack_seconds": get("oldest_bundle_unpack_seconds")?,
        // How long ago the oldest project still not purged was deleted. It waits 7 days on purpose (staff may restore
        // it until then), so this alone isn't a fault: kept for Gatus until it reads the overdue number below.
        "oldest_deleted_project_unpurged_seconds": get("oldest_deleted_project_unpurged_seconds")?,
        // How far past its 7-day restore window the oldest deleted project still not purged is: 0 while every one is
        // inside it. Its queued job purges it at 7 days and the daily sweep behind it within a day, so past a day
        // (86,400) both have stopped and its data outlives the promise.
        "deleted_project_purge_overdue_seconds": get("deleted_project_purge_overdue_seconds")?,
    })))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn ago(now: Instant, seconds: u64) -> Instant {
        now.checked_sub(Duration::from_secs(seconds)).expect("the clock has run long enough")
    }

    /// A request asking the database whose future is dropped (a timeout, a client gone) doesn't leave others served a
    /// stale answer for good: the guard clears it, an ask past its time no longer counts, and no answer older than a
    /// minute is given.
    #[test]
    fn a_dropped_ask_leaves_no_stale_answer() {
        let now = Instant::now() + Duration::from_secs(600);
        let answer = Some((ago(now, 30), json!({ "ok": true })));
        // Someone asking now: the 30-second-old answer meanwhile
        let mut r = Reused { answer: answer.clone(), failed: None, asking_since: Some(ago(now, 1)) };
        assert_eq!(decide(&mut r, now), Decision::Reuse(json!({ "ok": true })));
        // Their ask died 20 seconds ago: this request asks
        let mut r = Reused { answer: answer.clone(), failed: None, asking_since: Some(ago(now, 20)) };
        assert_eq!(decide(&mut r, now), Decision::Ask);
        // Someone asking, but the answer is over a minute old: ask anyway
        let mut r = Reused { answer: Some((ago(now, 70), json!({}))), failed: None, asking_since: Some(ago(now, 1)) };
        assert_eq!(decide(&mut r, now), Decision::Ask);
        // The guard clears the flag however the asking future ends
        reused().asking_since = Some(Instant::now());
        {
            let _asking = Asking;
        }
        assert!(reused().asking_since.is_none());
    }
}
