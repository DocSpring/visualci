//! Faint areas (`visualci_core::faint`): docspring/fleetlayer build 2798's text boxes changed fill under a 0.1
//! threshold at every pixel, and the build called them unchanged. A solid area like that is now a change, with the
//! note in the build's summary and get_snapshot's page.

use super::*;

fn fixture(name: &str) -> Vec<u8> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../crates/visualci-core/tests/fixtures/faint");
    std::fs::read(format!("{dir}/{name}.png")).expect("the fixture")
}

#[laravel::test]
async fn a_fill_that_changed_under_the_threshold_is_a_change(app: Application) -> laravel::Result<()> {
    Box::pin(faint(app)).await
}

async fn faint(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (_, _, token) = project_with_token().await?;
    let config = json!({ "threshold": 0.1 });
    let first = run(&app, &token, "c1", &config, &[("question", fixture("fill-base"))]).await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");
    let second = run(&app, &token, "c2", &config, &[("question", fixture("fill-head"))]).await;
    assert_eq!(second["stats"]["changed"], 1, "{second}");

    let page = get_snapshot(&app, &token, 2, "question").await;
    let faint = page["pages"][0]["faint"].as_array().cloned().unwrap_or_default();
    assert_eq!(faint.len(), 2, "{page}");
    assert!(faint.iter().all(|a| a["width"].as_u64() >= Some(900)), "{page}");
    let build = tool(&app, &token, "get_build", json!({ "build": "2" })).await;
    let summary = build["summary"].as_str().unwrap_or_default();
    assert!(summary.contains("faint changes across 2 areas"), "{summary}");
    Ok(())
}
