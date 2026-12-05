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

/// VISUALCI-PROD-SERVER-6: a run killed for running out of memory leaves its mark, the next run that takes the build
/// counts it, and once `processing::RUNS` runs have died the build fails saying why, rather than kill another worker.
#[laravel::test]
async fn runs_that_die_are_counted_and_the_build_fails_saying_its_worker_ran_out_of_memory(
    _app: Application,
) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    assert_eq!(processing::note_run_start(id).await?, 0, "the first run");
    // It died (no `note_run_end`): the next run finds its mark, and so on.
    assert_eq!(processing::note_run_start(id).await?, 1);
    assert_eq!(processing::note_run_start(id).await?, 2);
    // The third died too: the next run (a retry, or the sweep's) fails the build instead of processing it.
    let store = app::testing::fixtures::blob_store().await?;
    processing::run(id, &store, "test").await?;
    let failed = app::models::Build::find_or_fail(id).await?;
    let want = format!("the worker ran out of memory (or was killed) processing build #{}, 3 times", build.number);
    assert_eq!((failed.state.as_str(), failed.error.as_deref()), ("failed", Some(want.as_str())));
    assert_eq!(processing::note_run_start(id).await?, 0, "the count starts again");
    Ok(())
}

/// The job's try past `processing::RUNS` (its last allowed by `tries`) fails the build and the job with the same error:
/// the worker ran out of memory, not "attempted more than its tries allow".
#[laravel::test]
async fn a_retry_past_its_tries_fails_the_build_saying_its_worker_died(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    processing::note_run_start(id).await?;
    processing::note_run_start(id).await?;
    let error = processing::give_up(id).await?.expect("the build was processing");
    assert_eq!(
        error,
        format!("the worker ran out of memory (or was killed) processing build #{}, 2 times", build.number)
    );
    let failed = app::models::Build::find_or_fail(id).await?;
    assert_eq!((failed.state.as_str(), failed.error.as_deref()), ("failed", Some(error.as_str())));
    assert_eq!(processing::give_up(id).await?, None, "a build that isn't processing is left alone");

    // Tries that ended without dying (none left a mark) say only that.
    let other = processing_build().await?;
    let error = processing::give_up(other.id).await?.expect("processing");
    assert_eq!(error, format!("processing build #{} didn't finish in its 3 tries", other.number));
    Ok(())
}

/// A run that finishes clears the marks: one killed run before it doesn't count against the build's next runs.
#[laravel::test]
async fn a_run_that_finishes_forgets_the_runs_that_died(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    processing::note_run_start(id).await?;
    let store = app::testing::fixtures::blob_store().await?;
    processing::run(id, &store, "test").await?;
    assert_ne!(app::models::Build::find_or_fail(id).await?.state, "processing", "an empty build concludes");
    assert_eq!(processing::note_run_start(id).await?, 0);
    Ok(())
}

/// A run another job started holds the build: the try past its tries leaves it to that run.
#[laravel::test]
async fn giving_up_leaves_a_build_another_run_is_processing(_app: Application) -> laravel::Result<()> {
    let build = processing_build().await?;
    let id = build.id;
    let live = laravel::cache::lock(&format!("builds.process:{id}"), 30.seconds())?;
    assert!(live.acquire().await?, "the live run took the build");
    assert_eq!(processing::give_up(id).await?, None);
    assert_eq!(app::models::Build::find_or_fail(id).await?.state, "processing");
    Ok(())
}
