//! MCP `upload_snapshots` parses and decodes nothing in the app process (docs/design.md: customer PDFs are parsed
//! only on the render node): a PDF or image is registered by its hash alone, a PDF takes the fingerprint its renderer
//! reports once it's drawn, and an image's is computed in processing (sc-8999).

use app::models::{Blob, Build, Snapshot};
use app::testing::fixtures;
use base64::Engine;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const RENDERER: &str = "Bearer renderer-test-token";

async fn project_token() -> laravel::Result<String> {
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "docs").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok(token)
}

/// Call an MCP tool: (is_error, structured content or the first text block).
pub(crate) async fn call(app: &Application, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let response = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }),
        )
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let result = response.json()["result"].clone();
    let value = if result["structuredContent"].is_null() {
        json!(result["content"][0]["text"])
    } else {
        result["structuredContent"].clone()
    };
    (result["isError"].as_bool().unwrap_or(false), value)
}

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

async fn put(url: &str, bytes: Vec<u8>, content_type: &str) {
    let r = app::testing::fixtures::upload(url, content_type, bytes).await;
    assert!(r.status().is_success(), "uploading: {}", r.status());
}

async fn snapshot(name: &str) -> laravel::Result<Snapshot> {
    let build = Build::query().filter(Build::number.eq(1)).first().await?.expect("the build");
    Ok(app::domain::snapshots::named_in_build(build.id, name).await?.into_iter().next().expect("the snapshot"))
}

#[laravel::test]
async fn an_mcp_upload_fingerprints_nothing_in_the_app_and_takes_the_renderers(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(mcp_upload(app)).await
}

async fn mcp_upload(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (err, build) = call(&app, &token, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    // Not a PDF lopdf can parse: had the app fingerprinted it, it would have the file's SHA-256 as its fingerprint.
    let pdf = b"%PDF-1.4 an invoice from an agent".to_vec();
    let pdf_sha = visualci_core::sha256_hex(&pdf);
    let shot = png([10, 200, 30]);
    let b64 = base64::engine::general_purpose::STANDARD;
    let (err, up) = call(
        &app,
        &token,
        "upload_snapshots",
        json!({ "build": 1, "files": [
            { "name": "invoice", "content_base64": b64.encode(&pdf), "filename": "invoice.pdf" },
            { "name": "home", "content_base64": b64.encode(&shot), "filename": "home.png" },
        ]}),
    )
    .await;
    assert!(!err, "{up}");
    assert_eq!(up["snapshots"][0]["stored"], true, "{up}");

    // Registered by hash alone: no fingerprint worked out in this process, for the PDF or the image.
    assert_eq!(snapshot("invoice").await?.source_fingerprint, "");
    assert_eq!(snapshot("home").await?.source_fingerprint, "");
    let blob = Blob::find(pdf_sha.clone()).await?.expect("the PDF's blob");
    assert_eq!((blob.pdf_fingerprint, blob.pixel_fingerprint), (None, None));

    let (err, done) = call(&app, &token, "finalize_build", json!({ "build": 1 })).await;
    assert!(!err, "{done}");
    assert_eq!(done["state"], "processing", "waiting for the PDF's render: {done}");
    // The image's fingerprint was computed in processing.
    assert_eq!(
        snapshot("home").await?.source_fingerprint,
        visualci_core::image_hash::fingerprint_bytes(&shot).unwrap()
    );

    // The renderer draws the PDF and reports its fingerprint, which the blob and the snapshot take.
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    claimed.assert_ok();
    let job = claimed.json()["job"].clone();
    let (render_id, claim) = (job["id"].as_i64().expect("a render"), job["token"].as_str().unwrap().to_string());
    let page = png([40, 40, 40]);
    let page_sha = visualci_core::sha256_hex(&page);
    let uploads = app
        .post(format!("/internal/renderer/renders/{render_id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "files": [{ "sha256": page_sha, "size": page.len(), "content_type": "image/png" }] }))
        .await;
    uploads.assert_ok();
    if let Some(url) = uploads.json()["upload_urls"][&page_sha].as_str() {
        put(url, page.clone(), "image/png").await;
    }
    let drawn = "d".repeat(64);
    app.post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({
            "pages": [{ "image": page_sha, "image_fingerprint": visualci_core::image_hash::fingerprint_bytes(&page).unwrap(),
                "fingerprint": "e".repeat(64), "width": 16, "height": 16, "text": "Invoice" }],
            "document_fingerprint": drawn,
        }))
        .await
        .assert_ok();
    let invoice = snapshot("invoice").await?;
    assert_eq!((invoice.state.as_str(), invoice.source_fingerprint.as_str()), ("added", drawn.as_str()));
    assert_eq!(Blob::find(pdf_sha).await?.and_then(|b| b.pdf_fingerprint), Some(drawn));
    let build = Build::query().filter(Build::number.eq(1)).first().await?.expect("the build");
    assert_eq!(build.state, "completed");
    Ok(())
}

/// A name with backslashes is stored with `/` (`domain::snapshot_names`), from the REST API and from MCP alike: the
/// same snapshot keeps one name whatever built it (a Windows path, a shell that kept a backslash).
#[laravel::test]
async fn backslashes_in_snapshot_names_are_stored_as_slashes(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (err, build) = call(&app, &token, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    let b64 = base64::engine::general_purpose::STANDARD;
    let shot = png([10, 200, 30]);
    let files = json!([{ "name": r"screens\login", "content_base64": b64.encode(&shot), "filename": "login.png" }]);
    let (err, up) = call(&app, &token, "upload_snapshots", json!({ "build": 1, "files": files })).await;
    assert!(!err, "{up}");

    let pid = build["id"].as_str().expect("the build's id");
    let other = png([200, 10, 30]);
    let sent = json!({ "snapshots": [{
        "name": r"crates/egui_demo_app\/clock", "kind": "image", "sha256": visualci_core::sha256_hex(&other),
        "size": other.len(), "content_type": "image/png"
    }]});
    let registered = app
        .post(format!("/api/v1/builds/{pid}/snapshots"))
        .header("authorization", format!("Bearer {token}"))
        .json(sent)
        .await;
    registered.assert_ok();
    assert_eq!(
        registered.json()["snapshots"][0]["name"],
        "crates/egui_demo_app/clock",
        "answered with the stored name"
    );

    let build = Build::query().filter(Build::number.eq(1)).first().await?.expect("the build");
    let mut names: Vec<String> =
        Snapshot::query().filter(Snapshot::build_id.eq(build.id)).get().await?.into_iter().map(|s| s.name).collect();
    names.sort();
    assert_eq!(names, ["crates/egui_demo_app/clock", "screens/login"]);

    // Looked up by the name it was sent with, it's found.
    let args = json!({ "build": 1, "name": r"screens\login", "images": "none" });
    let (err, found) = call(&app, &token, "get_snapshot", args).await;
    assert!(!err, "{found}");
    let found: serde_json::Value = serde_json::from_str(found.as_str().expect("its answer")).expect("JSON");
    assert_eq!(found["name"], "screens/login", "{found}");
    Ok(())
}

/// `contact_sheet` with `images: "links"` sends no picture: each snapshot gets week-long links to its first page's
/// images with their sizes, for an agent to save and check itself (sc-8891).
#[laravel::test]
async fn a_contact_sheet_gives_links_in_place_of_its_picture(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (err, build) = call(&app, &token, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    let shot = png([10, 200, 30]);
    let b64 = base64::engine::general_purpose::STANDARD;
    let files = json!([{ "name": "screens/login", "content_base64": b64.encode(&shot), "filename": "login.png" }]);
    let (err, up) = call(&app, &token, "upload_snapshots", json!({ "build": 1, "files": files })).await;
    assert!(!err, "{up}");
    let (err, done) = call(&app, &token, "finalize_build", json!({ "build": 1 })).await;
    assert!(!err, "{done}");

    let sheet = |images: &str| {
        let args = json!({ "build": 1, "images": images });
        app.post("/mcp")
            .header("authorization", format!("Bearer {token}"))
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "contact_sheet", "arguments": args } }))
            .header("accept", "application/json, text/event-stream")
    };
    let content = |r: &laravel::testing::TestResponse| {
        let answer = r.json();
        answer["result"]["content"].as_array().cloned().unwrap_or_else(|| panic!("{answer}"))
    };
    let picture = content(&sheet("sheet").await);
    assert_eq!(picture.iter().map(|c| c["type"].clone()).collect::<Vec<_>>(), [json!("text"), json!("image")]);
    let linked = content(&sheet("links").await);
    assert_eq!(linked.len(), 1, "no picture: {linked:?}");
    let list: Value = serde_json::from_str(linked[0]["text"].as_str().unwrap()).expect("JSON");
    let images = &list["snapshots"][0]["images"];
    assert!(images["head"]["url"].as_str().unwrap().starts_with("http"), "{images}");
    assert_eq!(images["head"]["bytes"], json!(shot.len()), "{images}");
    assert!(images["base"].is_null(), "an added snapshot has no old version: {images}");
    Ok(())
}

/// sc-12745: `region` returns that part of each image at full size, to read small text without cropping the image
/// yourself; with `crop` too it's refused, and a region outside the image says so.
#[laravel::test]
async fn get_snapshot_returns_a_region_at_full_size(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (err, build) = call(&app, &token, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    let image = image::RgbaImage::from_pixel(3000, 2000, image::Rgba([200, 30, 30, 255]));
    let mut shot = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut shot), image::ImageFormat::Png).expect("a PNG encodes");
    let b64 = base64::engine::general_purpose::STANDARD;
    let files = json!([{ "name": "home", "content_base64": b64.encode(&shot), "filename": "home.png" }]);
    let (err, up) = call(&app, &token, "upload_snapshots", json!({ "build": 1, "files": files })).await;
    assert!(!err, "{up}");
    let (err, done) = call(&app, &token, "finalize_build", json!({ "build": 1 })).await;
    assert!(!err, "{done}");

    let region = json!({ "x": 100, "y": 50, "width": 240, "height": 120 });
    let result = raw(&app, &token, json!({ "build": 1, "name": "home", "images": "head", "region": region })).await;
    assert_eq!(result["isError"], json!(false), "{result}");
    let content = result["content"].as_array().expect("content");
    let label = content.iter().filter_map(|c| c["text"].as_str()).find(|t| t.starts_with("image (")).expect("a label");
    assert!(label.contains("the region 240x120 at 100,50") && !label.contains("scaled"), "{label}");
    let data = content.iter().find_map(|c| c["data"].as_str()).expect("an image");
    let cut = image::load_from_memory(&b64.decode(data).expect("base64")).expect("decodes");
    assert_eq!((cut.width(), cut.height()), (240, 120), "full size, not scaled to max_width");

    let outside = json!({ "x": 5000, "y": 0, "width": 10, "height": 10 });
    let result = raw(&app, &token, json!({ "build": 1, "name": "home", "images": "head", "region": outside })).await;
    let text = result["content"].to_string();
    assert!(text.contains("the region is outside it") && !text.contains("\"data\""), "{result}");

    let both = json!({ "build": 1, "name": "home", "crop": "changed", "region": region });
    let (err, refused) = call(&app, &token, "get_snapshot", both).await;
    assert!(err, "{refused}");
    assert_eq!(refused, "pass `crop` or `region`, not both");
    Ok(())
}

/// get_snapshot's whole `result`, every content block.
async fn raw(app: &Application, token: &str, args: Value) -> Value {
    let response = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "get_snapshot", "arguments": args } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    response.json()["result"].clone()
}
