//! A rerun that joins its first run's build through the nonce, after that build had failed unfinished (sc-12987):
//! `build create` reopens a build that timed out or whose GitHub Actions run ended, so the rerun's screenshots arrive
//! and its finalize compares the build. A build its CI job closed itself, or one that failed for another reason, stays
//! as it is.

use app::domain::processing::{ABORTED, TIMED_OUT, expire_abandoned, run_ended_error};
use app::domain::reruns::reopened_warning;
use app::models::Snapshot;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use super::reruns::{BLUE, RED, Run, build, check, finalize, project_token, send};

/// Nothing has arrived for build #number for over an hour: the sweep times it out.
async fn time_out(number: i64) -> laravel::Result<()> {
    let id = build(number).await?.id;
    db::query!(
        "UPDATE builds SET updated_at = now() - interval '61 minutes', created_at = now() - interval '62 minutes' \
         WHERE id = {id}"
    )
    .update()
    .await?;
    db::query!("UPDATE snapshots SET updated_at = now() - interval '61 minutes' WHERE build_id = {id}")
        .update()
        .await?;
    assert_eq!(expire_abandoned(Some(build(number).await?.project_id)).await?, 1);
    assert_eq!(build(number).await?.error_code.as_deref(), Some(TIMED_OUT));
    Ok(())
}

async fn names(number: i64) -> laravel::Result<Vec<String>> {
    let id = build(number).await?.id;
    let mut names: Vec<String> =
        Snapshot::query().filter(Snapshot::build_id.eq(id)).get().await?.into_iter().map(|s| s.name).collect();
    names.sort();
    Ok(names)
}

fn warnings(build: &app::models::Build) -> Vec<String> {
    serde_json::from_value(build.warnings.clone()).unwrap_or_default()
}

#[laravel::test]
async fn a_rerun_reopens_its_pipelines_build_that_timed_out_or_whose_run_ended(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(reopens(app)).await
}

async fn reopens(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = |commit, nonce| Run { name: "pdf", commit, branch: "main", nonce };

    // The first workflow's passing job sent invoice.png to the pipeline's build, #1. Another job failed, the finalize
    // never ran, and #1 timed out.
    let first = send(&app, &token, &pdf("c1", "pipeline-1-pdf"), &[("invoice.png", RED)]).await;
    time_out(1).await?;
    assert_eq!(check(1).await?.1.as_deref(), Some("timed_out"));

    // The rerun of the failed job names the same nonce: it gets #1 back, receiving again, and sends receipt.png.
    let rerun = send(&app, &token, &pdf("c1", "pipeline-1-pdf"), &[("receipt.png", BLUE)]).await;
    assert_eq!(rerun, first, "the rerun joins the pipeline's build");
    let reopened = build(1).await?;
    assert_eq!(
        (reopened.state.as_str(), reopened.error.as_deref(), reopened.error_code.as_deref(), reopened.completed_at),
        ("receiving", None, None, None),
        "{reopened:?}"
    );
    assert_eq!(check(1).await?.0, "in_progress");
    let warning = reopened_warning(Some(TIMED_OUT));
    assert_eq!(warning, "Reopened for a rerun after this build timed out.");
    assert_eq!(warnings(&reopened), vec![warning.clone()]);

    // Its finalize compares the whole build, and the warning stays.
    let done = finalize(&app, &token, &first, false).await;
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(names(1).await?, ["invoice.png", "receipt.png"]);
    assert!(warnings(&build(1).await?).contains(&warning), "{:?}", build(1).await?.warnings);
    assert_eq!(app::models::Build::query().count().await?, 1, "no second build was made");

    // #2 was closed when its GitHub Actions run failed. A re-run of its failed jobs (same run, same nonce) reopens it.
    let first = send(&app, &token, &pdf("c2", "run-2-pdf"), &[("invoice.png", RED)]).await;
    let (id, error) = (build(2).await?.id, run_ended_error("failed", "https://github.com/o/r/actions/runs/2"));
    db::query!(
        "UPDATE builds SET state = 'failed', conclusion = 'failed', error = {error}, completed_at = now() WHERE id = {id}"
    )
    .update()
    .await?;
    send(&app, &token, &pdf("c2", "run-2-pdf"), &[("receipt.png", BLUE)]).await;
    assert_eq!(warnings(&build(2).await?), ["Reopened for a rerun after its CI run ended."]);
    assert_eq!(finalize(&app, &token, &first, false).await["state"], "completed");

    // Its CI job closed #3 itself: a later `build create` with its nonce gets it back as it was.
    let first = send(&app, &token, &pdf("c3", "pipeline-3-pdf"), &[("invoice.png", RED)]).await;
    let closed = app
        .post(format!("/api/v1/builds/{first}/abort"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "message": "invoice.png was already uploaded to this build with other content" }))
        .await;
    closed.assert_ok();
    send(&app, &token, &pdf("c3", "pipeline-3-pdf"), &[]).await;
    let aborted = build(3).await?;
    assert_eq!((aborted.state.as_str(), aborted.error_code.as_deref()), ("failed", Some(ABORTED)), "{aborted:?}");
    assert!(warnings(&aborted).is_empty(), "{aborted:?}");

    // #4 failed for another reason: it stays failed too.
    send(&app, &token, &pdf("c4", "pipeline-4-pdf"), &[("invoice.png", RED)]).await;
    let id = build(4).await?.id;
    db::query!("UPDATE builds SET state = 'failed', conclusion = 'failed', error = 'boom' WHERE id = {id}")
        .update()
        .await?;
    send(&app, &token, &pdf("c4", "pipeline-4-pdf"), &[]).await;
    assert_eq!((build(4).await?.state.as_str(), build(4).await?.error.as_deref()), ("failed", Some("boom")));
    Ok(())
}
