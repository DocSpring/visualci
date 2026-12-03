//! The schedule (`laravel schedule:run` every minute, in production a CronJob): the builds sweep every five minutes;
//! retention, the groups check, the demo reset and the credit override reminders daily. Each run pushes its result to
//! a heartbeat, so a task that failed or stopped running alerts.

use laravel::schedule::{self, Schedule};

// The heartbeat every scheduled task pushes to (`crate::heartbeat`).
pub use crate::heartbeat;
pub mod credits;
pub mod demo;
pub mod retention;
pub mod staff;

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.call(sweep_builds).name("builds-sweep").every_five_minutes().without_overlapping().on_one_runner();
    schedule.command("retention:prune").daily_at("03:00").without_overlapping().on_one_runner();
    schedule.command("groups:check").daily_at("04:00").without_overlapping().on_one_runner();
    schedule.command("demo:reset").name("demo-reset").daily_at("05:00").without_overlapping().on_one_runner();
    schedule.command("credits:override-reminders").daily_at("06:00").without_overlapping().on_one_runner();
}

/// [`crate::domain::processing::sweep`], with its heartbeat (`VISUALCI_BUILDS_EXPIRE_HEARTBEAT_URL` and `_TOKEN`).
/// `/status` reports `oldest_processing_seconds` and `oldest_receiving_seconds`, which stay low while it runs.
async fn sweep_builds() -> laravel::Result<()> {
    let outcome = crate::domain::processing::sweep().await;
    match &outcome {
        Ok(swept) => tracing::info!(?swept, "builds swept"),
        Err(e) => tracing::error!(error = %e, "sweeping builds failed"),
    }
    heartbeat::push(heartbeat::Heartbeat::BuildsExpire, outcome.as_ref().map(|_| ()).map_err(ToString::to_string))
        .await;
    outcome.map(|_| ())
}
