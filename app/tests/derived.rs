//! Derived snapshots (`domain::derived`, visualci.yml `derived`): a picture of other snapshots settles once they're
//! approved, when every changed pixel lies inside where it draws them (`meta.derived_rects`, each naming its source),
//! each changed rectangle's source changed, and the rectangles are its approved version's. Anything else waits for a
//! person like any change.

use app::models::Build;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{World, boxes, review_as, reviewer, snapshot, world};

/// The landing page shows the app's home screen in its top-left 16 pixels (`boxes`' bits 1 and 16 draw there) and its
/// settings screen in the top-right 16 (bit 2); bit 4 draws between them, on the page's own copy.
fn shown() -> serde_json::Value {
    json!({ "derived_rects": [[0, 0, 16, 16, "app/home"], [96, 0, 16, 16, "app/settings"]] })
}

/// The landing page's rule, and with `chained` a docs page's that shows the landing page.
fn config(from: &[&str], chained: bool) -> serde_json::Value {
    let mut rules = vec![json!({ "snapshots": "site/**", "from": from })];
    if chained {
        rules.push(json!({ "snapshots": "docs/**", "from": "site/**" }));
    }
    json!({ "config": { "derived": rules } })
}

/// What one test sends: the pull request's landing page, its `meta`, and the rule's sources on main.
struct Case {
    landing: [u8; 3],
    meta: serde_json::Value,
    main_from: &'static [&'static str],
    /// The pull request deletes the home screen's test rather than changing the screen.
    home_removed: bool,
    /// A docs page (`docs/page`) shows the landing page in its top-left 16 pixels, and changes there.
    chained: bool,
}

impl Case {
    fn new(landing: [u8; 3], meta: serde_json::Value) -> Self {
        Self { landing, meta, main_from: &["app/**"], home_removed: false, chained: false }
    }
}

/// Sets a snapshot's `meta` in a build that's receiving.
async fn set_meta(id: &str, name: &str, meta: &serde_json::Value) -> laravel::Result<()> {
    if meta.is_null() {
        return Ok(());
    }
    let pid = id.parse::<laravel::str::Uuid>().unwrap();
    db::query!(
        "UPDATE snapshots SET meta = {meta} WHERE name = {name} \
           AND build_id = (SELECT id FROM builds WHERE pid = {pid})"
    )
    .update()
    .await?;
    Ok(())
}

fn docs_meta() -> serde_json::Value {
    json!({ "derived_rects": [[0, 0, 16, 16, "site/home"]] })
}

/// Main with white screens and a white landing page drawn with [`shown`]'s rectangles, then a pull request's build
/// (its rule's sources `app/**`) turning the home screen blue and the landing page to `case.landing`.
async fn pull_request(app: &Application, w: &World, case: Case) -> laravel::Result<Build> {
    let mut files = vec![("app/home", boxes(0)), ("app/settings", boxes(0)), ("site/home", boxes(0))];
    if case.chained {
        files.push(("docs/page", boxes(0)));
    }
    let id = Box::pin(w.start(app, "m1", "main", None, &["m0"], &files, config(case.main_from, case.chained))).await;
    set_meta(&id, "site/home", &shown()).await?;
    set_meta(&id, "docs/page", &docs_meta()).await?;
    Box::pin(w.finish(app, &id)).await;
    let mut files = vec![("app/settings", boxes(0)), ("site/home", case.landing)];
    if !case.home_removed {
        files.push(("app/home", boxes(1)));
    }
    if case.chained {
        files.push(("docs/page", boxes(1)));
    }
    let at = Some(("main", Some(7)));
    let id = Box::pin(w.start(app, "f1", "feat", at, &["m1", "m0"], &files, config(&["app/**"], case.chained))).await;
    set_meta(&id, "site/home", &case.meta).await?;
    set_meta(&id, "docs/page", &docs_meta()).await?;
    Ok(Box::pin(w.finish(app, &id)).await)
}

async fn hint(build: &Build) -> laravel::Result<Option<(String, String)>> {
    let home = snapshot(build, "site/home").await?;
    let mut hints = app::domain::derived::of_build(build).await?;
    Ok(hints.remove(&home.id).map(|h| (h.state.to_string(), h.label)))
}

fn said(state: &str, label: &str) -> Option<(String, String)> {
    Some((state.to_string(), label.to_string()))
}

#[laravel::test]
async fn a_picture_changed_inside_its_sources_settles_once_they_are_approved(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let b = Box::pin(pull_request(&app, &w, Case::new(boxes(1), shown()))).await?;
    assert_eq!(b.review_state, "pending");
    assert_eq!(hint(&b).await?, said("waiting", "Settles when its sources are approved: 1 of 1 still waiting"));
    // Approving the app's screen settles the picture of it, and with it the build
    let b = review_as(b, Some(ada.id), "approve", &["app/home"]).await?;
    assert_eq!(b.review_state, "approved");
    assert_eq!(snapshot(&b, "site/home").await?.review.as_deref(), Some("approved"));
    assert_eq!(hint(&b).await?, said("settled", "Settled: made of 1 approved snapshot (app)"));
    let summary = app::domain::derived::summary(b.id).await?;
    assert_eq!(summary.as_deref(), Some("1 derived snapshot settled with the snapshots it shows."));
    // Rejecting the screen takes the picture's approval back with it
    let b = review_as(b, Some(ada.id), "reject", &["app/home"]).await?;
    assert_eq!(b.review_state, "rejected");
    assert_eq!(snapshot(&b, "site/home").await?.review, None);
    Ok(())
}

/// A pull request's landing page that has to wait with this hint, even after the app's screen is approved.
async fn waits(app: &Application, case: Case, expected: Option<(String, String)>) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let b = Box::pin(pull_request(app, &w, case)).await?;
    assert_eq!(hint(&b).await?, expected);
    let b = review_as(b, Some(ada.id), "approve", &["app/home"]).await?;
    assert_eq!((b.review_state.as_str(), snapshot(&b, "site/home").await?.review), ("pending", None));
    Ok(())
}

#[laravel::test]
async fn a_picture_also_changed_outside_its_sources_waits(app: Application) -> laravel::Result<()> {
    // The same screen change, and the page's own copy between the screens changed too
    let expected = said("outside", "Changed outside the screens it shows");
    Box::pin(waits(&app, Case::new(boxes(1 | 4), shown()), expected)).await
}

#[laravel::test]
async fn a_picture_changed_where_it_shows_a_screen_that_didnt_change_waits(app: Application) -> laravel::Result<()> {
    // The settings tile changed, but the settings screen didn't: the picture shows something nobody approved there
    let expected = said("outside", "Changed where it shows a screen that didn't change");
    Box::pin(waits(&app, Case::new(boxes(1 | 2), shown()), expected)).await
}

#[laravel::test]
async fn a_picture_whose_rectangles_moved_waits(app: Application) -> laravel::Result<()> {
    // One rectangle widened over the whole page: it would vouch for anything, so it proves nothing
    let wide = json!({ "derived_rects": [[0, 0, 128, 64, "app/home"], [96, 0, 16, 16, "app/settings"]] });
    let expected = said("moved", "The screens it shows moved since its approved version");
    Box::pin(waits(&app, Case::new(boxes(1 | 4), wide), expected)).await
}

#[laravel::test]
async fn a_picture_with_no_rectangles_waits(app: Application) -> laravel::Result<()> {
    Box::pin(waits(&app, Case::new(boxes(1), json!(null)), None)).await
}

#[laravel::test]
async fn an_uploader_cannot_say_a_picture_was_checked(app: Application) -> laravel::Result<()> {
    // It sends the check's own words, with no rectangles: the comparison drops them
    let forged = json!({ "derived_check": "inside", "derived_touched": ["app/home"] });
    Box::pin(waits(&app, Case::new(boxes(1 | 4), forged), None)).await
}

#[laravel::test]
async fn a_picture_that_changed_size_is_outside(app: Application) -> laravel::Result<()> {
    // An 8 by 6 page where a 128 by 64 one was: its regions can't say where it changed
    let case = Case::new(crate::baselines::RED, shown());
    Box::pin(waits(&app, case, said("outside", "Changed outside the screens it shows"))).await
}

#[laravel::test]
async fn a_new_derived_source_settles_only_once_its_settings_are_approved(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let ada = reviewer(&w).await?;
    // Main names the settings screen alone; the pull request adds the home screen, which is a settings change
    let case = Case { main_from: &["app/settings"], ..Case::new(boxes(1), shown()) };
    let b = Box::pin(pull_request(&app, &w, case)).await?;
    let b = review_as(b, Some(ada.id), "approve", &["app/home"]).await?;
    assert_eq!(snapshot(&b, "site/home").await?.review, None, "the visualci.yml item still waits");
    let b = review_as(b, Some(ada.id), "approve", &[app::domain::snapshots::CONFIG_NAME]).await?;
    assert_eq!(b.review_state, "approved");
    assert_eq!(snapshot(&b, "site/home").await?.review.as_deref(), Some("approved"));
    Ok(())
}

#[laravel::test]
async fn an_approved_removal_doesnt_vouch_for_a_tile(app: Application) -> laravel::Result<()> {
    // The home screen's test is deleted and its tile repainted: approving the removal approves no pixels
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let case = Case { home_removed: true, ..Case::new(boxes(1), shown()) };
    let b = Box::pin(pull_request(&app, &w, case)).await?;
    assert_eq!(hint(&b).await?, said("outside", "Changed where it shows a screen that didn't change"));
    let b = review_as(b, Some(ada.id), "approve", &["app/home"]).await?;
    assert_eq!(snapshot(&b, "site/home").await?.review, None);
    Ok(())
}

#[laravel::test]
async fn a_picture_of_a_derived_picture_never_settles_by_it(app: Application) -> laravel::Result<()> {
    // The docs page shows the landing page, itself derived: it waits for a person even once the landing page settles,
    // so rejecting the home screen later can't leave it approved on a withdrawn approval
    let w = world().await?;
    let ada = reviewer(&w).await?;
    let case = Case { chained: true, ..Case::new(boxes(1), shown()) };
    let b = Box::pin(pull_request(&app, &w, case)).await?;
    let b = review_as(b, Some(ada.id), "approve", &["app/home"]).await?;
    assert_eq!(snapshot(&b, "site/home").await?.review.as_deref(), Some("approved"));
    assert_eq!(snapshot(&b, "docs/page").await?.review, None);
    assert_eq!(b.review_state, "pending");
    Ok(())
}

/// The snapshot page outlines where a derived picture draws each source, with its name, so the first approval of a
/// rule's picture sees what it stands for. Only a picture a rule names has them: another snapshot's `meta` draws none.
#[laravel::test]
async fn the_snapshot_page_shows_where_a_picture_draws_each_source(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let b = Box::pin(pull_request(&app, &w, Case::new(boxes(1), shown()))).await?;
    let project = app::models::Project::find_or_fail(b.project_id).await?;
    let org = app::models::Organization::find_or_fail(project.organization_id).await?;
    let ada = reviewer(&w).await?;
    let page = async |name: &str| {
        let s = snapshot(&b, name).await.unwrap();
        let path =
            format!("/api/ui/orgs/{}/projects/{}/builds/{}/snapshots/{}", org.slug, project.slug, b.number, s.pid);
        let ui = app.get(path).acting_as(&ada).await;
        ui.assert_ok();
        ui.json()["snapshot"]["derived_rects"].clone()
    };
    let landing = json!([
        { "x": 0, "y": 0, "width": 16, "height": 16, "source": "app/home" },
        { "x": 96, "y": 0, "width": 16, "height": 16, "source": "app/settings" },
    ]);
    assert_eq!(page("site/home").await, landing);
    set_meta(&b.pid.to_string(), "app/home", &shown()).await?;
    assert_eq!(page("app/home").await, serde_json::Value::Null, "not a derived picture");
    Ok(())
}
