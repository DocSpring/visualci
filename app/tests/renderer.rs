//! The renderer API: tokens on every route whatever the Host, claiming, uploading pages and completing a render, which
//! wakes the build waiting on it.

use app::models::{Build, Render, Snapshot};
use app::testing::fixtures;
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

fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 20, 30, 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

async fn put(url: &str, bytes: Vec<u8>, content_type: &str) {
    let r = reqwest::Client::new().put(url).header("content-type", content_type).body(bytes).send().await.unwrap();
    assert!(r.status().is_success(), "uploading: {}", r.status());
}

#[laravel::test]
async fn every_renderer_route_needs_its_token_whatever_the_host(app: Application) -> laravel::Result<()> {
    for host in ["renderer.cluster.local", "api.visualci.test", "evil.example.com"] {
        app.post("/internal/renderer/claim")
            .header("host", host)
            .json(json!({ "renderer_version": "1" }))
            .await
            .assert_status(401);
        app.post("/internal/renderer/renders/1/uploads")
            .header("host", host)
            .json(json!({ "files": [] }))
            .await
            .assert_status(401);
        app.post("/internal/renderer/renders/1/complete")
            .header("host", host)
            .json(json!({ "pages": [] }))
            .await
            .assert_status(401);
        app.get("/internal/renderer/metrics").header("host", host).await.assert_status(401);
    }
    // The renderer token doesn't read metrics, and the metrics token doesn't claim renders.
    app.get("/internal/renderer/metrics").header("authorization", RENDERER).await.assert_status(401);
    app.post("/internal/renderer/claim")
        .header("authorization", "Bearer metrics-test-token")
        .json(json!({ "renderer_version": "1" }))
        .await
        .assert_status(401);
    let metrics = app.get("/internal/renderer/metrics").header("authorization", "Bearer metrics-test-token").await;
    metrics.assert_ok();
    assert!(metrics.text().contains("visualci_renders_now{state=\"queued\"} 0"), "{}", metrics.text());
    Ok(())
}

#[laravel::test]
async fn a_render_is_claimed_drawn_and_completed_and_its_build_finishes(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let auth = format!("Bearer {token}");
    // A build with one PDF: its render is queued when the build processes.
    let build = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": "c1", "branch": "main", "parent_commits": ["c0"] }))
        .await
        .json()
        .clone();
    let id = build["id"].as_str().unwrap().to_string();
    let pdf = format!("%PDF-1.4 renderer test {id}").into_bytes();
    let sha = visualci_core::sha256_hex(&pdf);
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "invoice", "kind": "document", "fingerprint": sha, "sha256": sha, "size": pdf.len(),
            "content_type": "application/pdf"
        }]}))
        .await
        .json()
        .clone();
    put(registered["snapshots"][0]["upload_url"].as_str().unwrap(), pdf, "application/pdf").await;
    let waiting = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await.json().clone();
    assert_eq!(waiting["state"], "processing", "waiting for its render");

    // A renderer claims it, uploads its page and completes it.
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    claimed.assert_ok();
    let job: Value = claimed.json()["job"].clone();
    assert_eq!((job["engine"].as_str(), job["dpi"].as_u64()), (Some("pdfbox"), Some(140)));
    let (render_id, claim) = (job["id"].as_i64().unwrap(), job["token"].as_str().unwrap().to_string());
    let page = png();
    let page_sha = visualci_core::sha256_hex(&page);
    // Another claim's token can't upload.
    app.post(format!("/internal/renderer/renders/{render_id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", "not-the-claim")
        .json(json!({ "files": [{ "sha256": page_sha, "size": page.len(), "content_type": "image/png" }] }))
        .await
        .assert_status(401);
    let uploads = app
        .post(format!("/internal/renderer/renders/{render_id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "files": [{ "sha256": page_sha, "size": page.len(), "content_type": "image/png" }] }))
        .await;
    uploads.assert_ok();
    put(uploads.json()["upload_urls"][&page_sha].as_str().unwrap(), page.clone(), "image/png").await;
    let fingerprint = visualci_core::image_hash::fingerprint_bytes(&page).unwrap();
    let done = app
        .post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "pages": [{
            "image": page_sha, "image_fingerprint": fingerprint, "fingerprint": "f".repeat(64), "width": 8, "height": 8,
            "text": "Invoice 42"
        }]}))
        .await;
    done.assert_ok();
    assert_eq!(done.json()["state"], "done");

    // The render keeps its text by hash, and the build that waited on it finished.
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.pages[0]["text_sha"], visualci_core::sha256_hex(b"Invoice 42"));
    assert!(render.pages[0].get("text").is_none(), "{}", render.pages);
    let build = Build::query().filter(Build::number.eq(1)).first().await?.unwrap();
    assert_eq!(build.state, "completed");
    let snapshot = Snapshot::query().filter(Snapshot::build_id.eq(build.id)).first().await?.unwrap();
    assert_eq!(snapshot.state, "added");
    Ok(())
}
