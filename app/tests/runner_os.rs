//! A build with changes whose CI runner OS image differs from its baseline's says so (`domain::runner_os`), in its
//! check, page and get_build alike, through the build's warnings.

use laravel::testing::prelude::*;
use serde_json::json;

use crate::baselines::{GREEN, RED, World, world};

/// Main's build at `commit` on `image` (none: an older CLI), with the home page in `color`: its warnings.
async fn on(
    app: &Application,
    w: &World,
    commit: &str,
    parents: &[&str],
    image: Option<&str>,
    color: [u8; 3],
) -> Vec<String> {
    let extra = match image {
        Some(image) => json!({ "environment_info": { "provider": "github_actions", "image_os": image } }),
        None => json!({ "environment_info": { "provider": "github_actions" } }),
    };
    let id = Box::pin(w.start(app, commit, "main", None, parents, &[("web/home", color)], extra)).await;
    let build = Box::pin(w.finish(app, &id)).await;
    serde_json::from_value(build.warnings.clone()).unwrap_or_default()
}

fn os_line(warnings: &[String]) -> Option<&String> {
    warnings.iter().find(|w| w.contains("CI runner OS changed since the baseline"))
}

#[laravel::test]
async fn a_changed_build_on_a_new_runner_os_says_so(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    on(&app, &w, "m1", &["m0"], Some("ubuntu24"), RED).await;
    let warnings = on(&app, &w, "m2", &["m1", "m0"], Some("ubuntu26"), GREEN).await;
    let line = os_line(&warnings).expect("the OS line");
    assert!(line.contains("(build #1: ubuntu24 → ubuntu26)"), "{line}");
    assert!(line.contains("Pin runs-on to a fixed release."), "{line}");
    Ok(())
}

#[laravel::test]
async fn the_same_runner_os_says_nothing(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    on(&app, &w, "m1", &["m0"], Some("ubuntu24"), RED).await;
    let warnings = on(&app, &w, "m2", &["m1", "m0"], Some("ubuntu24"), GREEN).await;
    assert_eq!(os_line(&warnings), None);
    Ok(())
}

#[laravel::test]
async fn a_new_runner_os_with_nothing_changed_says_nothing(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    on(&app, &w, "m1", &["m0"], Some("ubuntu24"), RED).await;
    let warnings = on(&app, &w, "m2", &["m1", "m0"], Some("ubuntu26"), RED).await;
    assert_eq!(os_line(&warnings), None);
    Ok(())
}

#[laravel::test]
async fn a_baseline_that_names_no_runner_os_says_nothing(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    on(&app, &w, "m1", &["m0"], None, RED).await;
    let warnings = on(&app, &w, "m2", &["m1", "m0"], Some("ubuntu26"), GREEN).await;
    assert_eq!(os_line(&warnings), None);
    Ok(())
}
