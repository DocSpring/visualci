//! A pull request's screenshot that drifts past the threshold in steps each under it waits for review on the pull
//! request, not first in the merge queue (`domain::drift`); a reviewed change plus noise under the threshold still
//! passes. PDFs too, when the older version was drawn by the same renderer.

use app::models::Build;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::renderer::{claim, complete, page, png_of, put, uploads};

use crate::baselines::{World, grey_box, review_as, reviewer, snapshot, world};

/// Main's home page with no box, its visualci.yml at threshold 0.1, as every build here has it (so the settings are no
/// change to review).
async fn main_build(app: &Application) -> laravel::Result<(World, Build)> {
    let w = world().await?;
    let id = Box::pin(w.start(app, "m1", "main", None, &["m0"], &[("web/home", grey_box(0))], threshold())).await;
    let main = Box::pin(w.finish(app, &id)).await;
    Ok((w, main))
}

fn threshold() -> serde_json::Value {
    json!({ "config": { "threshold": 0.1 } })
}

/// Pull request 5's build at `sha`, its home page's box `darker` levels under white.
async fn step(app: &Application, w: &World, sha: &str, parents: &[&str], darker: u8) -> Build {
    let at = Some(("main", Some(5)));
    let id = Box::pin(w.start(app, sha, "feat-a", at, parents, &[("web/home", grey_box(darker))], threshold())).await;
    Box::pin(w.finish(app, &id)).await
}

#[laravel::test]
async fn two_steps_under_the_threshold_that_add_up_over_it_wait_on_the_pull_request(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(add_up(app)).await
}

async fn add_up(app: Application) -> laravel::Result<()> {
    let (w, main) = main_build(&app).await?;
    // 20 levels darker: under 0.1 (a grey delta of about 200 of the 352 it allows), nothing to review
    let first = step(&app, &w, "a1", &["m1", "m0"], 20).await;
    assert_eq!(first.review_state, "auto_approved");
    // 20 more: under 0.1 from the first, but 40 from main's, which nobody reviewed: it waits, over main's version
    let second = step(&app, &w, "a2", &["a1", "m1", "m0"], 40).await;
    let home = snapshot(&second, "web/home").await?;
    assert_eq!((home.state.as_str(), second.review_state.as_str()), ("changed", "pending"));
    assert_eq!(home.base_snapshot_id, Some(snapshot(&main, "web/home").await?.id));
    // A third build back at 20 levels is the first's version again: under it, and under main's
    let third = step(&app, &w, "a3", &["a2", "a1", "m1", "m0"], 20).await;
    assert_eq!(third.review_state, "auto_approved");
    Ok(())
}

#[laravel::test]
async fn a_reviewed_change_plus_noise_under_the_threshold_passes(app: Application) -> laravel::Result<()> {
    Box::pin(reviewed_plus_noise(app)).await
}

async fn reviewed_plus_noise(app: Application) -> laravel::Result<()> {
    let (w, _) = main_build(&app).await?;
    let ada = reviewer(&w).await?;
    // 40 levels darker, reviewed and approved
    let first = step(&app, &w, "a1", &["m1", "m0"], 40).await;
    assert_eq!(snapshot(&first, "web/home").await?.state, "changed");
    review_as(first, Some(ada.id), "approve", &[]).await?;
    // 20 more is under 0.1 from what Ada approved: it passes, measured from her review, not main's version
    let second = step(&app, &w, "a2", &["a1", "m1", "m0"], 60).await;
    assert_eq!(snapshot(&second, "web/home").await?.state, "unchanged");
    assert_eq!(second.review_state, "auto_approved");
    // And 20 more again: from the reviewed version that's 40, over it, so it waits
    let third = step(&app, &w, "a3", &["a2", "a1", "m1", "m0"], 80).await;
    assert_eq!(
        (snapshot(&third, "web/home").await?.state.as_str(), third.review_state.as_str()),
        ("changed", "pending")
    );
    Ok(())
}

/// Send PR 5's build (or main's, `pr` none) of one PDF, `invoice`, and draw its page: a white page `darker` levels
/// grey. The build's PDF bytes are its own, so each gets a render of its own.
async fn pdf_step(app: &Application, w: &World, sha: &str, parents: &[&str], pr: bool, darker: u8) -> Build {
    let at = pr.then_some(("main", Some(5)));
    let branch = if pr { "feat-a" } else { "main" };
    let id = Box::pin(w.start(app, sha, branch, at, parents, &[], threshold())).await;
    let auth = format!("Bearer {}", w.token);
    let pdf = format!("%PDF-1.4 drift {} {sha}", w.project.id).into_bytes();
    let sum = visualci_core::sha256_hex(&pdf);
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "invoice", "kind": "document", "fingerprint": sum, "sha256": sum, "size": pdf.len(),
            "content_type": "application/pdf"
        }]}))
        .await
        .json()
        .clone();
    if let Some(url) = registered["snapshots"][0]["upload_url"].as_str() {
        put(url, pdf, "application/pdf").await;
    }
    let finalized = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    assert_eq!(finalized.json()["state"], "processing", "waiting for its render");
    // The page: its own PDF fingerprint (its PNG's hash), so it's compared by its image
    let grey = 255 - darker;
    let png = png_of([grey, grey, grey, 255]);
    let (render_id, claimed) = claim(app).await;
    let urls = uploads(app, render_id, &claimed, &[&png]).await;
    if let Some(url) = urls[visualci_core::sha256_hex(&png)].as_str() {
        put(url, png.clone(), "image/png").await;
    }
    let mut listed = page(&png, "");
    listed["fingerprint"] = json!(visualci_core::sha256_hex(&png));
    complete(app, render_id, &claimed, json!([listed])).await.assert_ok();
    let pid: laravel::str::Uuid = id.parse().unwrap();
    let build = Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap();
    assert_eq!(build.state, "completed", "build {sha}");
    build
}

/// A PDF drifts the same way: two steps each under the threshold, drawn by the same renderer, add up to a change over
/// it, and the second waits on the pull request.
#[laravel::test]
async fn a_pdf_that_drifts_past_the_threshold_waits_on_the_pull_request(app: Application) -> laravel::Result<()> {
    Box::pin(pdf_drift(app, false)).await
}

/// When main's version was drawn by another renderer (here another DPI), the PDF isn't measured against it: its
/// drawing, not the document, would differ. The steps pass, as before.
#[laravel::test]
async fn a_pdf_drawn_by_another_renderer_is_not_measured_against(app: Application) -> laravel::Result<()> {
    Box::pin(pdf_drift(app, true)).await
}

async fn pdf_drift(app: Application, other_renderer: bool) -> laravel::Result<()> {
    let w = world().await?;
    let main = pdf_step(&app, &w, "m1", &["m0"], false, 0).await;
    let first = pdf_step(&app, &w, "a1", &["m1", "m0"], true, 20).await;
    assert_eq!(first.review_state, "auto_approved");
    let main_invoice = snapshot(&main, "invoice").await?;
    if other_renderer {
        let id = main_invoice.render_id.unwrap();
        db::query!("UPDATE renders SET renderer = 'pdfbox/72dpi/1' WHERE id = {id}").update().await?;
    }
    let second = pdf_step(&app, &w, "a2", &["a1", "m1", "m0"], true, 40).await;
    let invoice = snapshot(&second, "invoice").await?;
    if other_renderer {
        assert_eq!((invoice.state.as_str(), second.review_state.as_str()), ("unchanged", "auto_approved"));
    } else {
        assert_eq!((invoice.state.as_str(), second.review_state.as_str()), ("changed", "pending"));
        assert_eq!(invoice.base_snapshot_id, Some(main_invoice.id));
    }
    Ok(())
}
