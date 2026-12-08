//! Derived snapshots (`domain::derived`, visualci.yml `derived`): a picture of other snapshots settles once they're
//! approved, when every changed pixel lies inside where it draws them (`meta.derived_rects`). A change outside them,
//! or a picture with no rectangles, waits for a person like any change.

use app::models::Build;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{World, boxes, review_as, reviewer, snapshot, world};

/// The landing page shows the app's screen in its top-left 16 pixels (`boxes`' bit 1 and 16 draw there; bit 4 draws
/// beside it, on the page's own copy).
fn config() -> serde_json::Value {
    json!({ "config": { "derived": [{ "snapshots": "site/**", "from": "app/**" }] } })
}

/// Main with a white app screen and landing page, then a pull request's build changing both: the app screen to `app`,
/// the landing page to `landing`, sent with this `meta` (none when null).
async fn pull_request(
    app: &Application,
    w: &World,
    landing: [u8; 3],
    meta: serde_json::Value,
) -> laravel::Result<Build> {
    let id = Box::pin(w.start(
        app,
        "m1",
        "main",
        None,
        &["m0"],
        &[("app/home", boxes(0)), ("site/home", boxes(0))],
        config(),
    ))
    .await;
    Box::pin(w.finish(app, &id)).await;
    let files = [("app/home", boxes(1)), ("site/home", landing)];
    let id = Box::pin(w.start(app, "f1", "feat", Some(("main", Some(7))), &["m1", "m0"], &files, config())).await;
    if !meta.is_null() {
        let pid = id.parse::<laravel::str::Uuid>().unwrap();
        db::query!(
            "UPDATE snapshots SET meta = {meta} WHERE name = 'site/home' \
               AND build_id = (SELECT id FROM builds WHERE pid = {pid})"
        )
        .update()
        .await?;
    }
    Ok(Box::pin(w.finish(app, &id)).await)
}

async fn hint(build: &Build) -> laravel::Result<Option<(String, String)>> {
    let home = snapshot(build, "site/home").await?;
    let mut hints = app::domain::derived::of_build(build).await?;
    Ok(hints.remove(&home.id).map(|h| (h.state.to_string(), h.label)))
}

#[laravel::test]
async fn a_picture_changed_inside_its_sources_settles_once_they_are_approved(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let b = Box::pin(pull_request(&app, &w, boxes(1), json!({ "derived_rects": [[0, 0, 16, 16]] }))).await?;
    assert_eq!(b.review_state, "pending");
    let waiting = ("waiting".to_string(), "Settles when its sources are approved: 1 of 1 still waiting".to_string());
    assert_eq!(hint(&b).await?, Some(waiting));
    // Approving the app's screen settles the picture of it, and with it the build
    let b = review_as(b, Some(ada.id), "approve", &["app/home"]).await?;
    assert_eq!(b.review_state, "approved");
    assert_eq!(snapshot(&b, "site/home").await?.review.as_deref(), Some("approved"));
    let settled = ("settled".to_string(), "Settled: made of 1 approved snapshot (app)".to_string());
    assert_eq!(hint(&b).await?, Some(settled));
    let summary = app::domain::derived::summary(b.id).await?;
    assert_eq!(summary.as_deref(), Some("1 derived snapshot settled with the snapshots it shows."));
    // Rejecting the screen takes the picture's approval back with it
    let b = review_as(b, Some(ada.id), "reject", &["app/home"]).await?;
    assert_eq!(b.review_state, "rejected");
    assert_eq!(snapshot(&b, "site/home").await?.review, None);
    Ok(())
}

#[laravel::test]
async fn a_picture_also_changed_outside_its_sources_waits(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    // The same screen change, and the page's own copy beside it changed too
    let b = Box::pin(pull_request(&app, &w, boxes(1 | 4), json!({ "derived_rects": [[0, 0, 16, 16]] }))).await?;
    let outside = ("outside".to_string(), "Changed outside the screens it shows".to_string());
    assert_eq!(hint(&b).await?, Some(outside));
    let b = review_as(b, Some(ada.id), "approve", &["app/home"]).await?;
    assert_eq!(b.review_state, "pending");
    assert_eq!(snapshot(&b, "site/home").await?.review, None);
    Ok(())
}

/// A pull request's landing page `landing` sent with `meta`: no hint, and approving the app's screen leaves it waiting.
async fn ordinary_change(app: &Application, landing: [u8; 3], meta: serde_json::Value) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let b = Box::pin(pull_request(app, &w, landing, meta)).await?;
    assert_eq!(hint(&b).await?, None);
    let b = review_as(b, Some(ada.id), "approve", &["app/home"]).await?;
    assert_eq!((b.review_state.as_str(), snapshot(&b, "site/home").await?.review), ("pending", None));
    Ok(())
}

#[laravel::test]
async fn a_picture_with_no_rectangles_waits(app: Application) -> laravel::Result<()> {
    Box::pin(ordinary_change(&app, boxes(1), json!(null))).await
}

#[laravel::test]
async fn an_uploader_cannot_say_a_picture_was_checked(app: Application) -> laravel::Result<()> {
    // It sends the check's own word, with a change outside the screen and no rectangles: the comparison drops it
    Box::pin(ordinary_change(&app, boxes(1 | 4), json!({ "derived_check": "inside" }))).await
}

#[laravel::test]
async fn a_picture_that_changed_size_is_outside(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // An 8 by 6 page where a 128 by 64 one was: its regions can't say where it changed, so it waits
    let b =
        Box::pin(pull_request(&app, &w, crate::baselines::RED, json!({ "derived_rects": [[0, 0, 16, 16]] }))).await?;
    let outside = ("outside".to_string(), "Changed outside the screens it shows".to_string());
    assert_eq!(hint(&b).await?, Some(outside));
    Ok(())
}
