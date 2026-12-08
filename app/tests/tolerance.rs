//! A tolerance for how much of a page may change (`max_changed`, sc-10700): a page whose diff is within it is
//! `within_tolerance`, and its snapshot isn't a change, but it's still shown (in get_snapshot, with its changed
//! pixels). The file's value for a snapshot wins over the project's; a page that changes size always counts; and a
//! file that widens the tolerance hides more than one without it.

use app::models::{Build, Snapshot, SnapshotPage};
use app::testing::fixtures;
use laravel::db;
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
    let client = reqwest::Client::new();
    for (answer, (_, bytes)) in registered.json()["snapshots"].as_array().unwrap().iter().zip(shots) {
        if let Some(url) = answer["upload_url"].as_str() {
            let put =
                client.put(url).header("content-type", "image/png").body(bytes.clone()).send().await.expect("upload");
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
    let response = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "get_snapshot", "arguments": { "build": build, "name": name, "images": "none" } } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let body = response.json().clone();
    let text = body["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{body}"));
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[laravel::test]
async fn pages_within_max_changed_are_within_tolerance_and_shown(app: Application) -> laravel::Result<()> {
    Box::pin(tolerance(app)).await
}

async fn tolerance(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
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
    // The project allows 1% of a page (10 of a 32 × 32 screenshot's 1024 pixels); the file allows charts 2 pixels.
    db::query!("UPDATE projects SET max_changed = '1%' WHERE id = {project_id}").update().await?;
    let config = json!({ "max_changed": { "charts/**": "2px" } });
    let white = png(&[]);
    let names = ["charts/small", "charts/big", "home", "tall"];

    let first = run(&app, &token, "c1", &config, &names.map(|n| (n, white.clone()))).await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");

    // #2: two pixels on a chart are within the file's 2px, three aren't; five on the home page are within the
    // project's 1%; and a page that grew a row is a change whatever the tolerance.
    let (two, three, five) =
        (png(&[(0, 0), (1, 1)]), png(&[(0, 0), (1, 1), (2, 2)]), png(&[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)]));
    let shots = [("charts/small", two), ("charts/big", three), ("home", five), ("tall", sized(SIZE + 1, &[]))];
    let second = run(&app, &token, "c2", &config, &shots).await;
    assert_eq!(second["stats"]["changed"], 2, "{second}");
    for (name, state, page) in [
        ("charts/small", "unchanged", "within_tolerance"),
        ("charts/big", "changed", "changed"),
        ("home", "unchanged", "within_tolerance"),
        ("tall", "changed", "changed"),
    ] {
        let s = snapshot(2, name).await?;
        assert_eq!((s.state.as_str(), page_states(&s).await?), (state, vec![page.to_string()]), "{name}");
    }
    // Shown, never hidden: get_snapshot gives the page's state and its changed pixels.
    let mcp = get_snapshot(&app, &token, 2, "home").await;
    assert_eq!(mcp["pages"][0]["state"], "within_tolerance", "{mcp}");
    assert_eq!(mcp["pages"][0]["changed_pixels"], 5, "{mcp}");

    // A file that widens the tolerance hides more than one without it; narrowing it doesn't.
    let with = Build::query().filter(Build::number.eq(1)).first().await?.unwrap();
    let plain = with.clone();
    let (mut without, mut wider) = (with.clone(), with.clone());
    without.config = Some(json!({}));
    wider.config = Some(json!({ "max_changed": { "charts/**": "3px" } }));
    let project = app::models::Project::find_or_fail(project_id).await?;
    let settings = |b: &Build| app::domain::build_settings::BuildSettings::new(&project, b).expect("validates");
    let (with, without, wider) = (settings(&with), settings(&without), settings(&wider));
    // The file's 2px for charts is narrower than the project's 1% in another unit, so it can't be compared: it counts.
    assert!(with.hides_more_than(&without));
    assert!(wider.hides_more_than(&with));
    assert!(!with.hides_more_than(&wider));
    // Removing an entry hides more when its snapshots fall back to a larger tolerance: a broader glob's, or the
    // project's 1% (another unit than the chart's 2px, so it counts as larger).
    let build = |config: Value| {
        let mut b = plain.clone();
        b.config = Some(config);
        b
    };
    let narrow = build(json!({ "max_changed": { "**": "1000px", "charts/**": "2px" } }));
    let broad = build(json!({ "max_changed": "1000px" }));
    let (narrow, broad) = (settings(&narrow), settings(&broad));
    assert!(broad.hides_more_than(&narrow));
    assert!(!narrow.hides_more_than(&broad));
    assert!(without.hides_more_than(&with));
    Ok(())
}

#[laravel::test]
async fn changes_within_the_tolerance_dont_add_up_unseen(app: Application) -> laravel::Result<()> {
    Box::pin(drift(app)).await
}

/// Each build is compared with the image someone saw, not the last one let through: two steps of 2 pixels, each within
/// a 3px tolerance, are a change at the second (4 pixels from the approved image).
async fn drift(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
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
    let config = json!({ "max_changed": "3px" });
    run(&app, &token, "c1", &config, &[("chart", png(&[]))]).await;
    let two = run(&app, &token, "c2", &config, &[("chart", png(&[(0, 0), (1, 1)]))]).await;
    assert_eq!(two["review_state"], "auto_approved", "{two}");
    assert_eq!(page_states(&snapshot(2, "chart").await?).await?, vec!["within_tolerance"]);
    // 2 more pixels: 4 from the approved image, though only 2 from build #2's.
    let three = run(&app, &token, "c3", &config, &[("chart", png(&[(0, 0), (1, 1), (2, 2), (3, 3)]))]).await;
    assert_eq!(snapshot(3, "chart").await?.state, "changed", "{three}");
    Ok(())
}
