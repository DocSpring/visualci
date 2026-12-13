//! Image ignore regions (sc-9018): an ignore rule's `region` and `rects` leave those pixels out of the diff, for the
//! snapshots its glob matches. A change only inside them leaves the snapshot unchanged, a change partly outside is
//! reported by its outside regions alone, and get_snapshot and the review page list the masked areas.

use app::models::{Build, Snapshot, SnapshotPage, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const SIZE: u32 = 32;

/// A white 32 × 32 screenshot with these pixels black.
fn png(black: &[(u32, u32)]) -> Vec<u8> {
    sized(SIZE, black)
}

/// A white screenshot `height` pixels tall (and 32 wide) with these pixels black.
fn sized(height: u32, black: &[(u32, u32)]) -> Vec<u8> {
    let mut image = image::RgbaImage::from_pixel(SIZE, height, image::Rgba([255, 255, 255, 255]));
    for &(x, y) in black {
        image.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
    }
    encode(&image)
}

fn encode(image: &image::RgbaImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// Send and finalize one build of these screenshots on `main`, with this visualci.yml.
async fn run(app: &Application, token: &str, commit: &str, config: &Value, shots: &[(&str, Vec<u8>)]) -> Value {
    let auth = format!("Bearer {token}");
    let build = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": commit, "branch": "main", "config": config }))
        .await;
    build.assert_ok();
    let id = build.json()["id"].as_str().unwrap().to_string();
    let snapshots: Vec<Value> = shots
        .iter()
        .map(|(name, bytes)| {
            json!({
                "name": name, "kind": "image", "sha256": visualci_core::sha256_hex(bytes), "size": bytes.len(),
                "content_type": "image/png",
            })
        })
        .collect();
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": snapshots }))
        .await;
    registered.assert_ok();
    for (answer, (_, bytes)) in registered.json()["snapshots"].as_array().unwrap().iter().zip(shots) {
        if let Some(url) = answer["upload_url"].as_str() {
            let put = app::testing::fixtures::upload(url, "image/png", bytes.clone()).await;
            assert!(put.status().is_success(), "uploading: {}", put.status());
        }
    }
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    done.assert_ok();
    done.json().clone()
}

async fn snapshot(number: i32, name: &str) -> laravel::Result<Snapshot> {
    let build = Build::query().filter(Build::number.eq(number)).first().await?.expect("the build");
    let all = app::domain::snapshots::of_build(build.id).await?;
    let found = all.into_iter().find(|s| s.name == name).expect("the snapshot");
    Snapshot::find_or_fail(found.id).await
}

async fn page_states(snapshot: &Snapshot) -> laravel::Result<Vec<String>> {
    let pages = SnapshotPage::query().filter(SnapshotPage::snapshot_id.eq(snapshot.id)).get().await?;
    Ok(pages.into_iter().map(|p| p.state).collect())
}

async fn get_snapshot(app: &Application, token: &str, build: i32, name: &str) -> Value {
    tool(app, token, "get_snapshot", json!({ "build": build, "name": name, "images": "none" })).await
}

/// An MCP tool's answer, as JSON.
async fn tool(app: &Application, token: &str, name: &str, arguments: Value) -> Value {
    let response = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": name, "arguments": arguments } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let body = response.json().clone();
    let text = body["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{body}"));
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// A new organization's project `web`, and a project token for it.
async fn project_with_token() -> laravel::Result<(app::models::Organization, app::models::Project, String)> {
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok((org, project, token))
}

#[laravel::test]
async fn masked_areas_are_left_out_of_image_diffs(app: Application) -> laravel::Result<()> {
    Box::pin(masked_areas(app)).await
}

async fn masked_areas(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (org, project, token) = project_with_token().await?;
    // The bottom 8 px of the iOS screenshots, and a rectangle at the top left of the web ones. No pixels are let
    // through, so the two-pixel change counts where no mask covers it.
    let config = json!({ "max_changed": "0px", "ignore": [
        { "snapshots": "ios/**", "region": { "bottom": 8 } },
        { "snapshots": "web/**", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] },
    ] });
    let white = png(&[]);
    let bottom = png(&[(3, 30), (20, 27)]);

    // #1 adds them.
    let first = run(
        &app,
        &token,
        "c1",
        &config,
        &[("ios/home", white.clone()), ("android/home", white.clone()), ("web/home", white.clone())],
    )
    .await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");

    // #2: the same change at the bottom of each. Only inside the iOS mask: unchanged, its page `masked`. Android's
    // glob doesn't match, so it's a change; the web rectangle is elsewhere, so that's a change too.
    let second = run(
        &app,
        &token,
        "c2",
        &config,
        &[("ios/home", bottom.clone()), ("android/home", bottom.clone()), ("web/home", bottom.clone())],
    )
    .await;
    assert_eq!(second["stats"]["changed"], 2, "{second}");
    let ios = snapshot(2, "ios/home").await?;
    assert_eq!(ios.state, "unchanged");
    assert_eq!(page_states(&ios).await?, vec!["masked"]);
    assert_eq!(snapshot(2, "android/home").await?.state, "changed");
    assert_eq!(snapshot(2, "web/home").await?.state, "changed");
    let mcp = get_snapshot(&app, &token, 2, "ios/home").await;
    assert_eq!(mcp["pages"][0]["state"], "masked", "{mcp}");
    assert_eq!(mcp["pages"][0]["masked"], json!([{ "x": 0, "y": 24, "width": 32, "height": 8 }]), "{mcp}");
    assert_eq!(mcp["pages"][0]["masked_pixels"], 2, "{mcp}");
    assert_eq!(mcp["pages"][0]["regions"], json!([]), "{mcp}");
    let mcp = get_snapshot(&app, &token, 2, "android/home").await;
    assert_eq!(mcp["pages"][0]["masked"], json!([]), "{mcp}");
    assert_eq!(mcp["pages"][0]["regions"], json!([{ "x": 0, "y": 16, "width": 32, "height": 16 }]), "{mcp}");
    assert_eq!(mcp["pages"][0]["changed_pixels"], 2, "{mcp}");

    // #3: a change at the top as well as the bottom: changed, with the top's region only.
    let both = png(&[(3, 30), (20, 27), (2, 2)]);
    let third = run(&app, &token, "c3", &config, &[("ios/home", both)]).await;
    assert_eq!(third["stats"]["changed"], 1, "{third}");
    let ios = snapshot(3, "ios/home").await?;
    assert_eq!(ios.state, "changed");
    let mcp = get_snapshot(&app, &token, 3, "ios/home").await;
    let page = &mcp["pages"][0];
    assert_eq!(page["regions"], json!([{ "x": 0, "y": 0, "width": 16, "height": 16 }]), "{mcp}");
    assert_eq!((page["changed_pixels"].as_u64(), page["masked_pixels"].as_u64()), (Some(1), Some(2)), "{mcp}");

    // The review page's API has the same areas, for the hatching.
    let email = format!("{}@example.com", laravel::str::uuid7());
    let owner = create!(User { pid: laravel::str::uuid7(), name: "owner", email: email, staff: false }).await?;
    fixtures::member(&org, &owner, "admin").await?;
    let ui = app
        .get(format!("/api/ui/orgs/{}/projects/web/builds/3/snapshots/{}", org.slug, ios.pid))
        .acting_as(&owner)
        .await;
    ui.assert_ok();
    let ui = ui.json().clone();
    assert_eq!(ui["pages"][0]["diff"]["masked"], json!([{ "x": 0, "y": 24, "width": 32, "height": 8 }]), "{ui}");

    // "Compared with: previous build" diffs in the request, so it waits for one of the process's compare slots
    // (sc-10076): with every slot taken it doesn't answer, and it does once one comes free.
    let path = format!("/api/ui/orgs/{}/projects/web/builds/3/snapshots/{}?against=previous", org.slug, ios.pid);
    let slots = app::http::api::compare_slots::compare_slots().clone();
    let all = u32::try_from(slots.available_permits()).expect("a few slots");
    let held = slots.clone().acquire_many_owned(all).await.expect("every slot");
    let waited = tokio::time::timeout(std::time::Duration::from_millis(500), app.get(&path).acting_as(&owner)).await;
    assert!(waited.is_err(), "the view waits while every compare slot is taken");
    drop(held);
    let previous = app.get(&path).acting_as(&owner).await;
    previous.assert_ok();
    assert_eq!(previous.json()["against"], "previous", "{}", previous.json());

    // A file that adds a mask hides more than one without it: the build shows a visualci.yml change to review.
    let plain = Build::query().filter(Build::number.eq(1)).first().await?.unwrap();
    let mut without = plain.clone();
    without.config =
        Some(json!({ "ignore": [{ "snapshots": "web/**", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] }] }));
    let project = app::models::Project::find_or_fail(project.id).await?;
    let (with, without) = (
        app::domain::build_settings::BuildSettings::new(&project, &plain).expect("the stored config validates"),
        app::domain::build_settings::BuildSettings::new(&project, &without).expect("the stored config validates"),
    );
    assert!(with.hides_more_than(&without));
    assert!(!without.hides_more_than(&with));
    Ok(())
}

mod defaults;
mod faint;
mod history;
mod recompare;
mod retolerate;
mod review_filter;
mod tolerance;
