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
