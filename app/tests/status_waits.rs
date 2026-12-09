//! `/status` counts apart the builds that wait for something expected (their own renders, the branch's previous build
//! of the suite) and says how long renders have gone without one finishing. On 9 Dec 2026 an outreach replay's 757
//! renders held three builds 27 minutes: `oldest_processing_seconds` paged for a backlog the renderers were working
//! through.

use crate::renderer::{project_token, waiting_build_of};
use app::models::Build;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

async fn id_of(pid: &str) -> laravel::Result<i64> {
    let pid: laravel::str::Uuid = pid.parse()?;
    Ok(Build::query().filter(Build::pid.eq(pid)).first().await?.expect("the build").id)
}

async fn finish_renders(build_id: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE renders SET state = 'done', completed_at = now() \
         WHERE id IN (SELECT render_id FROM snapshots WHERE build_id = {build_id})"
    )
    .update()
    .await?;
    Ok(())
}

#[laravel::test]
async fn builds_waiting_for_renders_or_their_previous_build_count_apart(app: Application) -> laravel::Result<()> {
    Box::pin(waits(app)).await
}

async fn waits(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let first = id_of(&waiting_build_of(&app, &token, "c1", Some("first")).await).await?;
    let second = id_of(&waiting_build_of(&app, &token, "c2", Some("second")).await).await?;
    db::query!(
        "UPDATE builds SET finalized_at = now() - interval '20 minutes', created_at = now() - interval '20 minutes' \
         WHERE id IN ({first}, {second})"
    )
    .update()
    .await?;
    db::query!("UPDATE renders SET created_at = now() - interval '20 minutes'").update().await?;

    // Both wait for their renders, and none has finished: the backlog isn't a stuck build, the stall is the render's.
    let status = app.get("/status").await.json().clone();
    assert_eq!(status["builds_waiting_for_renders"], 2, "{status}");
    assert_eq!(
        (status["builds_processing"].clone(), status["oldest_processing_seconds"].clone()),
        (json!(0), json!(0))
    );
    assert!(status["render_stall_seconds"].as_i64().unwrap() >= 20 * 60, "{status}");

    // One render finishes: the renderers are working, so the other's 20 minutes queued isn't a stall.
    finish_renders(first).await?;
    let status = app.get("/status").await.json().clone();
    assert!(status["render_stall_seconds"].as_i64().unwrap() < 60, "{status}");
    assert_eq!(
        (status["builds_waiting_for_renders"].clone(), status["builds_processing"].clone()),
        (json!(1), json!(1))
    );
    assert!(status["oldest_processing_seconds"].as_i64().unwrap() >= 20 * 60, "{status}");

    // The second is a CI subset build of the same suite: it waits for the first, which is still processing.
    finish_renders(second).await?;
    db::query!(
        "UPDATE builds SET subset = true, mode = 'ci', finalized_at = now() - interval '5 minutes' WHERE id = {second}"
    )
    .update()
    .await?;
    db::query!("UPDATE builds SET mode = 'ci' WHERE id = {first}").update().await?;
    let status = app.get("/status").await.json().clone();
    assert_eq!(status["builds_waiting_for_previous"], 1, "{status}");
    assert_eq!(status["builds_processing"], 1, "only the first: {status}");
    assert_eq!(status["render_stall_seconds"], 0, "nothing queued: {status}");

    // Past the wait's 30 minutes it counts again: the sweep should have run it.
    db::query!("UPDATE builds SET finalized_at = now() - interval '31 minutes' WHERE id = {second}").update().await?;
    let status = app.get("/status").await.json().clone();
    assert_eq!(
        (status["builds_waiting_for_previous"].clone(), status["builds_processing"].clone()),
        (json!(0), json!(2))
    );
    Ok(())
}
