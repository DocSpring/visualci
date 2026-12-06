//! PDFs the renderer can't open without a password (sc-10424), and renders a build dropped when it ran out of credits:
//! neither is a renderer failure, so neither counts in `visualci_renders_finished_24h{state="failed"}`.

use super::renderer::{RENDERER, claim, mcp, metrics, project_token, send_build, waiting_build_of};
use app::models::{Build, Render};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const WARNING: &str = "encrypted: VisualCI can't open this PDF without its password, so it has no pages to show.";

/// Report the next claimed render as encrypted, as the renderer does: no pages, `encrypted`, and its warning.
async fn report_encrypted(app: &Application) -> i64 {
    let (render_id, claim_token) = claim(app).await;
    let r = app
        .post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim_token)
        .json(json!({ "pages": [], "encrypted": true, "warnings": [WARNING] }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["state"], "done", "{}", r.text());
    render_id
}

/// The state build `n`'s one snapshot is in, as get_build shows it.
async fn snapshot_state(app: &Application, token: &str, n: i64) -> Value {
    let build = mcp(app, token, "get_build", json!({ "build": n, "include_unchanged": true })).await;
    build["snapshots"].as_array().and_then(|s| s.first()).cloned().unwrap_or_default()
}

/// An encrypted PDF is done with no pages and a warning that explains it, never failed or alerting. It's compared by
/// its file: the same bytes again are unchanged, other bytes are changed. Pages are never charged for it.
#[laravel::test]
async fn an_encrypted_pdf_is_done_with_a_warning_and_compared_by_its_file(app: Application) -> laravel::Result<()> {
    Box::pin(encrypted(app)).await
}

async fn encrypted(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build_of(&app, &token, "e1", Some("locked a")).await;
    let render_id = report_encrypted(&app).await;
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.state, "done");
    assert_eq!(render.warning.as_deref(), Some(WARNING));
    let first = snapshot_state(&app, &token, 1).await;
    assert_eq!(first["state"], "added", "{first}");
    assert_eq!(first["warning"], WARNING, "{first}");
    let build = Build::query().filter(Build::commit_sha.eq("e1")).first().await?.unwrap();
    assert_eq!(build.state, "completed");
    assert_eq!(build.charged["rendered_pages"], 0, "{}", build.charged);

    // The same file again: nothing to draw, and unchanged.
    send_build(&app, &token, "e2", Some("locked a")).await;
    let next = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    assert_eq!(next.json()["job"], Value::Null, "the same PDF isn't drawn again");
    let same = snapshot_state(&app, &token, 2).await;
    assert_eq!(same["state"], "unchanged", "{same}");

    // Another file that can't be opened either: changed, since its bytes differ.
    waiting_build_of(&app, &token, "e3", Some("locked b")).await;
    report_encrypted(&app).await;
    let other = snapshot_state(&app, &token, 3).await;
    assert_eq!(other["state"], "changed", "{other}");

    let snapshot = mcp(&app, &token, "get_snapshot", json!({ "build": 3, "name": "invoice" })).await;
    assert_eq!(snapshot["warning"], WARNING, "{snapshot}");
    let text = metrics(&app).await;
    assert!(text.contains("visualci_renders_finished_24h{state=\"failed\"} 0"), "not a renderer failure: {text}");
    Ok(())
}

/// A report with no pages that doesn't say it's encrypted is still a renderer failure.
#[laravel::test]
async fn a_report_with_no_pages_that_isnt_encrypted_fails(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build_of(&app, &token, "n1", Some("nothing")).await;
    let (render_id, claim_token) = claim(&app).await;
    let r = app
        .post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim_token)
        .json(json!({ "pages": [] }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["state"], "failed", "{}", r.text());
    Ok(())
}

/// A queued render its build dropped when the organization ran out of credits isn't a renderer failure: it never
/// reached a renderer, so it stays out of the failed count VisualCIRendersFailing alerts on (sc-10424).
#[laravel::test]
async fn renders_dropped_for_credits_arent_counted_as_renderer_failures(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build_of(&app, &token, "c1", Some("unpaid")).await;
    let build = Build::query().filter(Build::commit_sha.eq("c1")).first().await?.unwrap();
    let id = build.id;
    db::query!("UPDATE builds SET state = 'failed' WHERE id = {id}").update().await?;
    app::domain::processing::drop_unneeded_renders(id).await?;
    let failed: i64 = db::query!(
        "SELECT COUNT(*)::BIGINT FROM renders WHERE state = 'failed' AND error = 'its build ran out of credits'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(failed, 1, "the render was dropped");
    let text = metrics(&app).await;
    assert!(text.contains("visualci_renders_finished_24h{state=\"failed\"} 0"), "not a renderer failure: {text}");
    Ok(())
}
