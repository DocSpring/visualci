//! The schedule (`laravel schedule:run` every minute, in production a CronJob): the builds and renders sweep every minute;
//! retention, the groups check, the demo reset, the credit override reminders and the deleted projects' purge daily.
//! Each run pushes its result to a heartbeat, so a task that failed or stopped running alerts; the purge is watched
//! through `/status` instead (`oldest_deleted_project_unpurged_seconds`).

use laravel::schedule::{self, Schedule};

// The heartbeat every scheduled task pushes to (`crate::heartbeat`).
pub use crate::heartbeat;
pub mod credits;
pub mod demo;
pub mod retention;
pub mod scheduler_pool;
pub mod staff;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.call(sweep_builds).name("builds-sweep").every_minute().without_overlapping().on_one_runner();
    schedule.command("retention:prune").daily_at("03:00").without_overlapping().on_one_runner();
    schedule.command("groups:check").daily_at("04:00").without_overlapping().on_one_runner();
    schedule.command("demo:reset").name("demo-reset").daily_at("05:00").without_overlapping().on_one_runner();
    schedule.command("credits:override-reminders").daily_at("06:00").without_overlapping().on_one_runner();
    schedule.call(purge_projects).name("projects-purge").daily_at("02:00").without_overlapping().on_one_runner();
}

/// [`crate::domain::project_deletion::sweep`]: deleted projects past their 7 days whose queued purge was lost.
/// `/status` reports `oldest_deleted_project_unpurged_seconds`, which stays under 8 days while this or the jobs run.
async fn purge_projects() -> laravel::Result<()> {
    let store = crate::storage::BlobStore::current().await?;
    let outcome = crate::domain::project_deletion::sweep(Some(&store)).await;
    match &outcome {
        Ok(n) => tracing::info!(purged = n, "deleted projects swept"),
        Err(e) => tracing::error!(error = %e, "sweeping deleted projects failed"),
    }
    outcome.map(|_| ())
}

/// [`crate::domain::processing::sweep`], with its heartbeat (`VISUALCI_BUILDS_EXPIRE_HEARTBEAT_URL` and `_TOKEN`).
/// `/status` reports `oldest_processing_seconds` and `oldest_receiving_seconds`, which stay low while it runs.
async fn sweep_builds() -> laravel::Result<()> {
    // Each part's time is logged, so a slow sweep says which part was slow (7 Dec 2026, Sentry
    // VISUALCI-PROD-SERVER-D: three runs of this task took 5-10 s instead of the usual 0.35 s)
    let started = std::time::Instant::now();
    let outcome = crate::domain::processing::sweep().await;
    let ms = started.elapsed().as_millis();
    match &outcome {
        Ok(swept) => tracing::info!(?swept, ms, "builds swept"),
        Err(e) => tracing::error!(error = %e, ms, "sweeping builds failed"),
    }
    // Bundle uploads too (sc-8868): a lost dispatch, an unpacking that stopped, and old objects.
    let started = std::time::Instant::now();
    let store = crate::storage::BlobStore::current().await.ok();
    let bundles = crate::domain::bundles::sweep(store.as_ref()).await;
    let ms = started.elapsed().as_millis();
    match &bundles {
        Ok(swept) => tracing::info!(?swept, ms, "bundle uploads swept"),
        Err(e) => tracing::error!(error = %e, ms, "sweeping bundle uploads failed"),
    }
    // Renders a renderer or a job left behind (5 Dec 2026, render 798): expired claims queued again or failed, deleted
    // projects' renders failed, lost checks queued again. `/internal/renderer/metrics` reports what's past its budget
    // (`visualci_renders_overdue`) whether this runs or not.
    let started = std::time::Instant::now();
    let renders = crate::domain::renders::sweep().await;
    let ms = started.elapsed().as_millis();
    match &renders {
        Ok(swept) => tracing::info!(?swept, ms, "renders swept"),
        Err(e) => tracing::error!(error = %e, ms, "sweeping renders failed"),
    }
    let outcome = outcome.and_then(|_| bundles.map(|_| ())).and_then(|()| renders.map(|_| ()));
    heartbeat::push(heartbeat::Heartbeat::BuildsExpire, outcome.as_ref().map(|_| ()).map_err(ToString::to_string))
        .await;
    outcome.map(|_| ())
}
