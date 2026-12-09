//! Stored regions leave the server as every surface shows them (`diffs::shown`), whatever version of the diff stored
//! them: none for a page whose width changed, and for one that only grew taller the shared rows' regions plus one box
//! over the strip only one image has.

use app::models::Snapshot;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::json;
use visualci_core::diff::Region;

/// The regions the review page (and the MCP and API, which read the same detail) gives the snapshot's changed pages.
async fn shown(store: &app::storage::BlobStore, name: &str) -> laravel::Result<Vec<Vec<Region>>> {
    let id: Option<i64> = db::query!(
        "SELECT s.id FROM snapshots s JOIN snapshot_pages p ON p.snapshot_id = s.id \
         WHERE s.name = {name} AND p.diff_id IS NOT NULL ORDER BY s.id DESC LIMIT 1"
    )
    .scalar()
    .await?;
    let snapshot = Snapshot::find_or_fail(id.expect("a compared snapshot")).await?;
    let detail = app::domain::detail::review_detail(&snapshot, store, 3).await?;
    Ok(detail.pages.iter().filter_map(|p| p.diff.as_ref().map(|d| d.regions.clone())).collect())
}

/// Store the snapshot's diffs as an earlier version of the diff did, with these regions.
async fn stored_as(name: &str, regions: serde_json::Value) -> laravel::Result<()> {
    db::query!(
        "UPDATE diffs SET result = jsonb_set(result, '{{regions}}', {regions}) WHERE id IN \
         (SELECT p.diff_id FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id WHERE s.name = {name})"
    )
    .update()
    .await?;
    Ok(())
}

#[laravel::test]
async fn stored_regions_are_shown_by_the_size_change_rule(_app: Application) -> laravel::Result<()> {
    Box::pin(async {
        let store = fixtures::blob_store().await?;
        app::domain::demo::screenshots_seed(&store, "1").await?;

        // The seed's invoice moved from Letter to A4, stored as visualcihq/gotenberg build 6's CSV page was by
        // vci-diff-1: a box over the whole page and five inside it. Its width changed: none on any page.
        let r = |x: u32, y: u32, width: u32, height: u32| json!({ "x": x, "y": y, "width": width, "height": height });
        stored_as(
            "invoice_typical.pdf",
            json!([
                r(0, 0, 1190, 1637),
                r(560, 1408, 64, 32),
                r(624, 352, 64, 16),
                r(144, 352, 48, 16),
                r(224, 352, 32, 16)
            ]),
        )
        .await?;
        let invoice = shown(&store, "invoice_typical.pdf").await?;
        assert!(!invoice.is_empty() && invoice.iter().all(Vec::is_empty), "{invoice:?}");
        // The build's summary line (MCP get_build, the GitHub check) counts them as shown: no "(5 regions)".
        let snapshot = Snapshot::query().filter(Snapshot::name.eq("invoice_typical.pdf")).get().await?;
        let changed = snapshot.iter().find(|s| s.state == "changed").expect("the resized invoice");
        let build = app::models::Build::find_or_fail(changed.build_id).await?;
        let line = app::domain::summary::summary_line(&build).await?.unwrap_or_default();
        assert!(line.contains("invoice_typical.pdf") && !line.contains("region"), "{line}");

        // The web app's phone dashboard grew from 420 to 520 px, stored with the strip merged into a box above it:
        // the strip's own box, then the change cut where the strip starts.
        stored_as("dashboard/390-light", json!([r(0, 400, 195, 120)])).await?;
        let reg = |x, y, width, height| Region { x, y, width, height };
        assert_eq!(
            shown(&store, "dashboard/390-light").await?,
            vec![vec![reg(0, 420, 195, 100), reg(0, 400, 195, 20)]]
        );
        Ok(())
    })
    .await
}
