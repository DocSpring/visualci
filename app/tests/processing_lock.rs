//! The build's processing lock (`processing::exclusive`): a live run renews its hold for as long as it works, and a
//! run whose worker was killed stops renewing it, so the build is free again soon after. (On 3 Dec 2026 a deploy killed
//! a run holding a 20-minute lock, and its build sat in processing until the lock expired.)

use std::time::Duration;

use app::domain::processing::{self, Hold};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;

const SHORT: Hold = Hold { seconds: 2, heartbeat: Duration::from_millis(400) };

#[laravel::test]
async fn a_live_run_keeps_the_build_for_longer_than_its_hold(_app: Application) -> laravel::Result<()> {
    let build_id = 9_000_001;
    // A run that works for twice its hold: another run trying meanwhile still finds the build taken.
    let run = processing::exclusive_with(build_id, 0, SHORT, || async {
        tokio::time::sleep(Duration::from_secs(4)).await;
        Ok(())
    });
    let other = async {
        tokio::time::sleep(Duration::from_secs(3)).await;
        processing::exclusive_with(build_id, 0, SHORT, || async { Ok(()) }).await
    };
    let (first, second) = tokio::join!(run, other);
    first?;
    let err = second.expect_err("the build is still held, 3 s into a 2 s hold");
    assert!(err.is::<laravel::cache::LockTimeout>(), "{err}");
    // Once the run ends, the build is free.
    processing::exclusive_with(build_id, 0, SHORT, || async { Ok(()) }).await?;
    Ok(())
}

#[laravel::test]
async fn a_killed_runs_hold_lapses(_app: Application) -> laravel::Result<()> {
    let build_id = 9_000_002;
    // A run whose worker died: it took the build and never renewed or released it.
    let dead = laravel::cache::lock(&format!("builds.process:{build_id}"), 2.seconds())?;
    assert!(dead.acquire().await?, "the dead run took the build");
    let err = processing::exclusive_with(build_id, 0, SHORT, || async { Ok(()) }).await.expect_err("still held");
    assert!(err.is::<laravel::cache::LockTimeout>(), "{err}");
    tokio::time::sleep(Duration::from_secs(3)).await;
    processing::exclusive_with(build_id, 0, SHORT, || async { Ok(()) }).await?;
    Ok(())
}

/// A build left processing, as a killed run leaves it.
async fn processing_build() -> laravel::Result<app::models::Build> {
    use app::domain::builds::{self, CreateParams};
    let org =
        app::testing::fixtures::organization(&format!("oom-{}", &laravel::str::uuid7().simple().to_string()[24..]))
            .await?;
    let project = app::testing::fixtures::project(&org, "web").await?;
    let params: CreateParams = serde_json::from_value(serde_json::json!({ "commit": "c1", "branch": "main" }))?;
    let build = builds::create(&project, &params, None).await.map_err(|e| laravel::Error::msg(format!("{e:?}")))?;
    let id = build.id;
    laravel::db::query!("UPDATE builds SET state = 'processing', finalized_at = now() WHERE id = {id}")
        .update()
        .await?;
    app::models::Build::find_or_fail(id).await
}

/// A run whose worker dies (out of memory, SIGKILL): it took the build, and ran neither its end nor its mark's drop.
async fn run_that_dies(build_id: i64) -> laravel::Result<i64> {
    let (died, mark) = processing::note_run_start(build_id).await?;
    std::mem::forget(mark);
    Ok(died)
}

/// How many runs before the next one died, ending that next one cleanly.
async fn died_before_next_run(build_id: i64) -> laravel::Result<i64> {
    let (died, mark) = processing::note_run_start(build_id).await?;
    mark.end(false).await?;
    Ok(died)
}

/// VISUALCI-PROD-SERVER-6: a run killed for running out of memory leaves its mark, the next run that takes the build
/// counts it, and once `processing::RUNS` runs have died the build fails saying why, rather than kill another worker.
#[laravel::test]
async fn runs_that_die_are_counted_and_the_build_fails_saying_its_worker_ran_out_of_memory(
    _app: Application,
) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    assert_eq!(run_that_dies(id).await?, 0, "the first run");
    // It died: the next run finds its mark, and so on.
    assert_eq!(run_that_dies(id).await?, 1);
    assert_eq!(run_that_dies(id).await?, 2);
    // The third died too: the next run (a retry, or the sweep's) fails the build instead of processing it.
    let store = app::testing::fixtures::blob_store().await?;
    processing::run(id, &store, "test").await?;
    let failed = app::models::Build::find_or_fail(id).await?;
    let want = "VisualCI ran out of memory processing this build (3 times), so it stopped trying. The fault is \
                VisualCI's, not your build's: re-run the CI job to try again, and tell us at support if it happens again.";
    assert_eq!((failed.state.as_str(), failed.error.as_deref()), ("failed", Some(want)));
    assert_eq!(failed.error_code.as_deref(), Some(processing::WORKER_DIED));
    assert_eq!(failed.conclusion.as_deref(), Some("failed"));
    assert_eq!(died_before_next_run(id).await?, 0, "the count starts again");
    Ok(())
}

/// A run cut off by the job's timeout (its future dropped) or by a panic didn't die: its mark goes with it, and the
/// next run doesn't count it.
#[laravel::test]
async fn a_run_cut_off_by_its_timeout_or_a_panic_is_not_counted_as_dying(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    // The job's timeout: the run's future is dropped mid-run.
    let run = async {
        let (_, _mark) = processing::note_run_start(id).await?;
        std::future::pending::<()>().await;
        Ok::<(), laravel::Error>(())
    };
    assert!(tokio::time::timeout(Duration::from_millis(200), run).await.is_err(), "the run timed out");
    // The drop clears the mark in a task of its own.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(died_before_next_run(id).await?, 0, "a run that timed out");
    // A panic: caught, as the queue catches a job's panic.
    let context = laravel::context::Context::current().expect("the test's context");
    let panicked = tokio::spawn(context.scope(async move {
        let (_, _mark) = processing::note_run_start(id).await.expect("the run took the build");
        panic!("the run panicked");
    }))
    .await;
    assert!(panicked.is_err(), "the run panicked");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(died_before_next_run(id).await?, 0, "a run that panicked");
    // A run that dies still counts.
    run_that_dies(id).await?;
    assert_eq!(died_before_next_run(id).await?, 1);
    Ok(())
}

/// The job's try past `processing::RUNS` (its last allowed by `tries`), when runs died: it fails the build and the job
/// with the same error, that the worker ran out of memory, not "attempted more than its tries allow".
#[laravel::test]
async fn a_retry_past_its_tries_fails_the_build_saying_its_worker_died(app: Application) -> laravel::Result<()> {
    use app::jobs::process_build::ProcessBuild;
    let build = processing_build().await?;
    let id = build.id;
    run_that_dies(id).await?;
    run_that_dies(id).await?;
    let result = app.job(ProcessBuild { build_id: id }).attempt(processing::RUNS + 1).await;
    result.assert_failed();
    let error = "VisualCI ran out of memory processing this build (2 times), so it stopped trying. The fault is \
                 VisualCI's, not your build's: re-run the CI job to try again, and tell us at support if it happens \
                 again."
        .to_string();
    assert_eq!(result.error().map(ToString::to_string), Some(error.clone()));
    let failed = app::models::Build::find_or_fail(id).await?;
    assert_eq!((failed.state.as_str(), failed.error.as_deref()), ("failed", Some(error.as_str())));
    assert_eq!(failed.error_code.as_deref(), Some(processing::WORKER_DIED));
    assert_eq!(processing::give_up(id).await?, processing::GaveUp::Nothing, "a build that isn't processing");
    Ok(())
}

/// Tries that ran out without a worker dying (errors before a run took the build, such as the database being down)
/// fail the job but leave the build processing for the sweep, as before the tries counted deaths.
#[laravel::test]
async fn a_retry_past_its_tries_without_deaths_leaves_the_build_for_the_sweep(app: Application) -> laravel::Result<()> {
    use app::jobs::process_build::ProcessBuild;
    let build = processing_build().await?;
    let id = build.id;
    died_before_next_run(id).await?;
    let result = app.job(ProcessBuild { build_id: id }).attempt(processing::RUNS + 1).await;
    result.assert_failed();
    let error = result.error().map(ToString::to_string).unwrap_or_default();
    assert!(error.contains("left processing for the sweep"), "{error}");
    let left = app::models::Build::find_or_fail(id).await?;
    assert_eq!((left.state.as_str(), left.error.as_deref()), ("processing", None));
    Ok(())
}

/// A run that finishes clears the marks: one killed run before it doesn't count against the build's next runs.
#[laravel::test]
async fn a_run_that_finishes_forgets_the_runs_that_died(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    run_that_dies(id).await?;
    let store = app::testing::fixtures::blob_store().await?;
    processing::run(id, &store, "test").await?;
    assert_ne!(app::models::Build::find_or_fail(id).await?.state, "processing", "an empty build concludes");
    assert_eq!(died_before_next_run(id).await?, 0);
    Ok(())
}

/// The marks are bookkeeping: a cache that refuses them doesn't decide the build's outcome. (The cache is Postgres's
/// `cache` table; a trigger refuses this build's mark alone.)
#[laravel::test]
async fn a_cache_error_in_the_marks_does_not_fail_the_build(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    laravel::db::query!(
        "CREATE TABLE refused_cache_keys (key text PRIMARY KEY);
         CREATE FUNCTION refuse_cache_keys() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
           IF EXISTS (SELECT 1 FROM refused_cache_keys r WHERE NEW.key LIKE '%' || r.key) THEN
             RAISE EXCEPTION 'the cache refuses %', NEW.key;
           END IF;
           RETURN NEW;
         END $$;
         CREATE TRIGGER refuse_cache_keys BEFORE INSERT OR UPDATE ON cache FOR EACH ROW EXECUTE FUNCTION refuse_cache_keys()"
    )
    .unprepared()
    .await?;
    let key = format!("process-running:{id}");
    laravel::db::query!("INSERT INTO refused_cache_keys (key) VALUES ({key})").update().await?;
    assert!(processing::note_run_start(id).await.is_err(), "the cache refuses the mark");
    let store = app::testing::fixtures::blob_store().await?;
    let out = processing::run(id, &store, "test").await;
    laravel::db::query!(
        "DROP TRIGGER refuse_cache_keys ON cache; DROP FUNCTION refuse_cache_keys(); DROP TABLE refused_cache_keys"
    )
    .unprepared()
    .await?;
    out?;
    let state = app::models::Build::find_or_fail(id).await?.state;
    assert!(state != "processing" && state != "failed", "an empty build concludes, mark or not: {state}");
    Ok(())
}

/// The try past its tries waits for a dead run's hold to lapse, as a run does, rather than give up on the build at once.
#[laravel::test]
async fn giving_up_waits_for_a_dead_runs_hold_to_lapse(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    run_that_dies(id).await?;
    let dead = laravel::cache::lock(&format!("builds.process:{id}"), 2.seconds())?;
    assert!(dead.acquire().await?, "the dead run's hold");
    assert!(matches!(processing::give_up(id).await?, processing::GaveUp::Died(_)));
    assert_eq!(app::models::Build::find_or_fail(id).await?.state, "failed");
    Ok(())
}

/// A run another job started holds the build: the try past its tries leaves it to that run.
#[laravel::test]
async fn giving_up_leaves_a_build_another_run_is_processing(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    run_that_dies(id).await?;
    let live = laravel::cache::lock(&format!("builds.process:{id}"), 30.seconds())?;
    assert!(live.acquire().await?, "the live run took the build");
    assert_eq!(processing::give_up(id).await?, processing::GaveUp::Nothing);
    assert_eq!(app::models::Build::find_or_fail(id).await?.state, "processing");
    Ok(())
}

/// Staff stop a build whose runs keep dying (`processing::stop`): it fails with `stopped`, its count of runs that died
/// starts again, and a build that already ended can't be stopped.
#[laravel::test]
async fn staff_stop_a_build_whose_runs_keep_dying(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    run_that_dies(id).await?;
    run_that_dies(id).await?;
    let stopped = processing::stop(id, None).await?.expect("a processing build stops");
    assert_eq!(stopped.state, "failed");
    assert_eq!(stopped.error_code.as_deref(), Some(processing::STOPPED));
    assert_eq!(
        stopped.error.as_deref(),
        Some("VisualCI's team stopped this build. Re-run the CI job to send it again.")
    );
    assert_eq!(died_before_next_run(id).await?, 0, "the count starts again");
    let refused = processing::stop(id, Some("again")).await?.expect_err("it already ended");
    assert!(refused.contains("is failed"), "{refused}");
    Ok(())
}
