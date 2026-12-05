//! The builds sweep (every minute): abandoned builds expire, idle local builds close, builds that stopped
//! progressing run again, and builds stuck for hours fail. `/status` reports how far behind the background work is.

use app::domain::builds::{self, CreateParams};
use app::domain::processing::{self, LOCAL_IDLE, STUCK, TIMED_OUT, timed_out_error};
use app::models::Build;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;

async fn build(project: &app::models::Project, commit: &str, mode: &str) -> laravel::Result<i64> {
    let params: CreateParams =
        serde_json::from_value(serde_json::json!({ "commit": commit, "branch": "main", "mode": mode }))?;
    let build = builds::create(project, &params, None).await.map_err(|e| laravel::Error::msg(format!("{e:?}")))?;
    Ok(build.id)
}

#[laravel::test]
async fn the_sweep_expires_closes_restarts_and_gives_up(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "docs").await?;
    let abandoned = build(&project, "a1", "ci").await?;
    let idle_local = build(&project, "a2", "local").await?;
    let stuck = build(&project, "a3", "ci").await?;
    let slow = build(&project, "a4", "ci").await?;
    let fresh = build(&project, "a5", "ci").await?;
    db::query!(
        "UPDATE builds SET updated_at = now() - interval '2 hours', created_at = now() - interval '2 hours' \
         WHERE id = {abandoned}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE builds SET state = 'completed', review_state = 'pending', updated_at = now() - interval '8 days', \
           created_at = now() - interval '8 days' WHERE id = {idle_local}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE builds SET state = 'processing', finalized_at = now() - interval '7 hours', \
           updated_at = now() - interval '7 hours' WHERE id = {stuck}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE builds SET state = 'processing', finalized_at = now() - interval '20 minutes', \
           updated_at = now() - interval '20 minutes' WHERE id = {slow}"
    )
    .update()
    .await?;

    let status = app.get("/status").await;
    status.assert_ok();
    let status = status.json().clone();
    assert!(status["oldest_processing_seconds"].as_i64().unwrap() >= 7 * 3600, "{status}");
    assert!(status["oldest_receiving_seconds"].as_i64().unwrap() >= 2 * 3600, "{status}");
    assert_eq!(status["builds_processing"], 2);
    assert_eq!(status["oldest_forge_sync_seconds"], 0, "no forge memberships: {status}");

    let swept = processing::sweep().await?;
    assert_eq!(swept.expired, 1);
    assert_eq!(swept.idle_local_closed, 1);
    assert_eq!(swept.stuck_failed, 1);
    assert_eq!(swept.restarted, 1, "{swept:?}");

    let b = Build::find_or_fail(abandoned).await?;
    assert_eq!((b.state.as_str(), b.error_code.as_deref()), ("failed", Some(TIMED_OUT)));
    assert_eq!(b.error, Some(timed_out_error(30)), "the project's default timeout");
    let b = Build::find_or_fail(idle_local).await?;
    assert_eq!(b.review_state, "closed");
    assert_eq!(b.warnings, serde_json::json!([LOCAL_IDLE]));
    let b = Build::find_or_fail(stuck).await?;
    assert_eq!((b.state.as_str(), b.error.as_deref()), ("failed", Some(STUCK)));
    // Run again (the test queue runs it at once): an empty build concludes.
    assert_ne!(Build::find_or_fail(slow).await?.state, "processing");
    assert_eq!(Build::find_or_fail(fresh).await?.state, "receiving", "a build still arriving is left alone");

    let again = processing::sweep().await?;
    assert_eq!(again, processing::Swept::default(), "a second sweep finds nothing");
    Ok(())
}

/// A build whose run was killed (a deploy) after the job's next attempt found the dead run's hold and left: the sweep
/// runs it again once the hold has lapsed, a few minutes after its last change, and never while a live run holds it
/// (4 Dec 2026, build 1069 sat in processing with no job).
#[laravel::test]
async fn the_sweep_runs_a_stalled_build_again_once_nothing_holds_it(_app: Application) -> laravel::Result<()> {
    use laravel::time::ToSpan;
    let org = fixtures::organization("acme").await?;
    let project = fixtures::project(&org, "docs").await?;
    let stalled = build(&project, "b1", "ci").await?;
    db::query!(
        "UPDATE builds SET state = 'processing', finalized_at = now() - interval '5 minutes', \
           updated_at = now() - interval '4 minutes' WHERE id = {stalled}"
    )
    .update()
    .await?;
    let held = laravel::cache::lock(&format!("builds.process:{stalled}"), 120.seconds())?;
    assert!(held.acquire().await?, "the test takes the build's hold");
    assert_eq!(processing::sweep().await?.restarted, 0, "a run holds it");
    assert_eq!(Build::find_or_fail(stalled).await?.state, "processing");
    held.release().await?;
    assert_eq!(processing::sweep().await?.restarted, 1, "nothing holds it now");
    assert_ne!(Build::find_or_fail(stalled).await?.state, "processing", "run again: an empty build concludes");
    Ok(())
}
