//! PDFs with no pages, and whose fault a failed render was (9 Dec 2026: two of FOP's test PDFs had no pages, and their
//! renders tripped VisualCIRendersFailing). A PDF with no pages is a result: done with none and a warning, a change from
//! a base with pages, the same as another with none. A PDF the renderer can't read is the input's fault: shown on its
//! snapshot as the PDF's, and counted apart from the renderer's own failures, which the alert reads.

use super::renderer::{
    RENDERER, claim, complete, mcp, metrics, page, png, project_token, put, uploads, waiting_build_of,
};
use app::models::Render;
use app::testing::fixtures;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const EMPTY: &str = "empty: this PDF has no pages.";

/// Report the next claimed render: `body` as the renderer sends it.
async fn report(app: &Application, body: Value) -> (i64, Value) {
    let (render_id, claim_token) = claim(app).await;
    let r = app
        .post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim_token)
        .json(body)
        .await;
    r.assert_ok();
    (render_id, r.json().clone())
}

/// Draw the next claimed render as one page.
async fn draw_one_page(app: &Application) {
    let (render_id, claim_token) = claim(app).await;
    let png = png();
    let sha = visualci_core::sha256_hex(&png);
    let urls = uploads(app, render_id, &claim_token, &[&png]).await;
    put(urls[&sha].as_str().unwrap(), png.clone(), "image/png").await;
    complete(app, render_id, &claim_token, json!([page(&png, "Invoice")])).await.assert_ok();
}

/// Build `n`'s one snapshot, as get_build shows it.
async fn snapshot(app: &Application, token: &str, n: i64) -> Value {
    let build = mcp(app, token, "get_build", json!({ "build": n, "include_unchanged": true })).await;
    build["snapshots"].as_array().and_then(|s| s.first()).cloned().unwrap_or_default()
}

#[laravel::test]
async fn a_pdf_with_no_pages_is_a_result_compared_as_having_none(app: Application) -> laravel::Result<()> {
    Box::pin(no_pages(app)).await
}

async fn no_pages(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    // A PDF with a page, then one with none: done, not failed, and a change.
    let token = project_token().await?;
    waiting_build_of(&app, &token, "a1", Some("one page")).await;
    draw_one_page(&app).await;
    waiting_build_of(&app, &token, "a2", Some("no pages")).await;
    let (render_id, answer) = report(&app, json!({ "pages": [], "empty": true, "warnings": [EMPTY] })).await;
    assert_eq!(answer["state"], "done", "{answer}");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!((render.state.as_str(), render.warning.as_deref()), ("done", Some(EMPTY)));
    let emptied = snapshot(&app, &token, 2).await;
    assert_eq!(emptied["state"], "changed", "its base had a page: {emptied}");
    assert_eq!(emptied["warning"], EMPTY, "{emptied}");
    let answer = mcp(&app, &token, "get_snapshot", json!({ "build": 2, "name": "invoice" })).await;
    assert_eq!((answer["base_pages"].clone(), answer["head_pages"].clone()), (json!(1), json!(0)), "{answer}");
    assert_eq!(answer["warning"], EMPTY, "{answer}");

    // Two PDFs with no pages, whatever their bytes (a producer's dates): the same.
    let token = project_token().await?;
    waiting_build_of(&app, &token, "b1", Some("empty, written at 10:00")).await;
    report(&app, json!({ "pages": [], "empty": true, "warnings": [EMPTY] })).await;
    waiting_build_of(&app, &token, "b2", Some("empty, written at 10:05")).await;
    report(&app, json!({ "pages": [], "empty": true, "warnings": [EMPTY] })).await;
    let same = snapshot(&app, &token, 2).await;
    assert_eq!(same["state"], "unchanged", "{same}");

    // Neither is a failure of anyone's.
    let text = metrics(&app).await;
    assert!(text.contains("visualci_renders_finished_24h{state=\"failed\",fault=\"renderer\"} 0"), "{text}");
    assert!(text.contains("visualci_renders_finished_24h{state=\"failed\",fault=\"input\"} 0"), "{text}");
    Ok(())
}

#[laravel::test]
async fn a_pdf_that_cant_be_read_is_the_inputs_fault_not_the_renderers(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    // The renderer found the PDF itself unreadable (permanent): the input's fault, said so on its snapshot.
    waiting_build_of(&app, &token, "c1", Some("truncated")).await;
    let error = "pdfbox-render failed (exit status: 4): End-of-File, expected line";
    let (render_id, answer) = report(&app, json!({ "error": error, "permanent": true })).await;
    assert_eq!(answer["state"], "failed", "{answer}");
    assert_eq!(Render::find_or_fail(render_id).await?.fault.as_deref(), Some("input"));
    let failed = snapshot(&app, &token, 1).await;
    assert_eq!(failed["state"], "failed", "{failed}");
    let said = failed["error"].as_str().unwrap_or_default();
    assert!(said.starts_with("this PDF can't be read or drawn") && said.contains("End-of-File"), "{failed}");

    // A timeout is the renderer's.
    let token = project_token().await?;
    waiting_build_of(&app, &token, "d1", Some("slow")).await;
    let (render_id, _) = report(&app, json!({ "error": "timed out after 300s" })).await;
    assert_eq!(Render::find_or_fail(render_id).await?.fault, None);

    let text = metrics(&app).await;
    assert!(text.contains("visualci_renders_finished_24h{state=\"failed\",fault=\"input\"} 1"), "{text}");
    assert!(text.contains("visualci_renders_finished_24h{state=\"failed\",fault=\"renderer\"} 1"), "{text}");
    Ok(())
}
