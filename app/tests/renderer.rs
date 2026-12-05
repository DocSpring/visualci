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
    png_of([10, 20, 30, 255])
}

fn png_of(rgba: [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba(rgba));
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
    assert!(metrics.text().contains("visualci_gallery_purges_failed_7d 0"), "{}", metrics.text());
    Ok(())
}

/// A build on main with one PDF, waiting for its render. Returns the build's id.
async fn waiting_build(app: &Application, token: &str, commit: &str) -> String {
    waiting_build_of(app, token, commit, None).await
}

/// A build waiting on its PDF's render; `pdf` names the PDF's text (two builds sending the same one share its render),
/// else it's the build's own.
async fn waiting_build_of(app: &Application, token: &str, commit: &str, pdf: Option<&str>) -> String {
    let (id, finalized) = send_build(app, token, commit, pdf).await;
    assert_eq!(finalized["state"], "processing", "waiting for its render");
    id
}

/// A build on main with one PDF (as [`waiting_build_of`]), finalized: its id and the finalize answer.
async fn send_build(app: &Application, token: &str, commit: &str, pdf: Option<&str>) -> (String, Value) {
    let auth = format!("Bearer {token}");
    let build = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": commit, "branch": "main", "parent_commits": [] }))
        .await
        .json()
        .clone();
    let id = build["id"].as_str().unwrap().to_string();
    let pdf = format!("%PDF-1.4 renderer test {}", pdf.unwrap_or(&id)).into_bytes();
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
    // A PDF another build already sent needs no upload.
    if let Some(url) = registered["snapshots"][0]["upload_url"].as_str() {
        put(url, pdf, "application/pdf").await;
    }
    let finalized =
        app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await.json().clone();
    (id, finalized)
}

/// Claim the next render: its id and the claim's token.
async fn claim(app: &Application) -> (i64, String) {
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    claimed.assert_ok();
    let job: Value = claimed.json()["job"].clone();
    (job["id"].as_i64().unwrap(), job["token"].as_str().unwrap().to_string())
}

/// Ask for upload URLs for these PNGs: the answer's `upload_urls`.
async fn uploads(app: &Application, render_id: i64, claim: &str, pngs: &[&[u8]]) -> Value {
    let files: Vec<Value> = pngs
        .iter()
        .map(|b| json!({ "sha256": visualci_core::sha256_hex(b), "size": b.len(), "content_type": "image/png" }))
        .collect();
    let r = app
        .post(format!("/internal/renderer/renders/{render_id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", claim)
        .json(json!({ "files": files }))
        .await;
    r.assert_ok();
    r.json()["upload_urls"].clone()
}

/// A page as a renderer reports it.
fn page(png: &[u8], text: &str) -> Value {
    json!({
        "image": visualci_core::sha256_hex(png), "image_fingerprint": visualci_core::image_hash::fingerprint_bytes(png).unwrap(),
        "fingerprint": "f".repeat(64), "width": 8, "height": 8, "text": text,
    })
}

async fn complete(app: &Application, render_id: i64, claim: &str, pages: Value) -> laravel::testing::TestResponse {
    app.post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", claim)
        .json(json!({ "pages": pages }))
        .await
}

#[laravel::test]
async fn a_render_is_claimed_drawn_and_completed_and_its_build_finishes(app: Application) -> laravel::Result<()> {
    Box::pin(claimed_drawn_completed(app)).await
}

async fn claimed_drawn_completed(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build(&app, &token, "c1").await;

    // A renderer claims it, uploads its page and completes it.
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    let job: Value = claimed.json()["job"].clone();
    assert_eq!((job["engine"].as_str(), job["dpi"].as_u64()), (Some("pdfbox"), Some(140)));
    let (render_id, claim) = (job["id"].as_i64().unwrap(), job["token"].as_str().unwrap().to_string());
    let page_png = png();
    let page_sha = visualci_core::sha256_hex(&page_png);
    // Another claim's token can't upload.
    app.post(format!("/internal/renderer/renders/{render_id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", "not-the-claim")
        .json(json!({ "files": [{ "sha256": page_sha, "size": page_png.len(), "content_type": "image/png" }] }))
        .await
        .assert_status(401);
    let urls = uploads(&app, render_id, &claim, &[&page_png]).await;
    put(urls[&page_sha].as_str().unwrap(), page_png.clone(), "image/png").await;
    let done = complete(&app, render_id, &claim, json!([page(&page_png, "Invoice 42")])).await;
    done.assert_ok();
    assert_eq!(done.json()["state"], "done");

    // The render keeps its text by hash, and the build that waited on it finished.
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.pages[0]["text_sha"], visualci_core::sha256_hex(b"Invoice 42"));
    assert!(render.pages[0].get("text").is_none(), "{}", render.pages);
    // The page image keeps the size the renderer measured, for get_snapshot's base_size and head_size.
    let blob = app::models::Blob::find(page_sha.clone()).await?.expect("the page's blob");
    assert_eq!(
        (blob.width, blob.height),
        (render.pages[0]["width"].as_i64().map(|w| w as i32), render.pages[0]["height"].as_i64().map(|h| h as i32))
    );
    assert!(blob.width.is_some(), "the page image's width is recorded");
    let build = Build::query().filter(Build::number.eq(1)).first().await?.unwrap();
    assert_eq!(build.state, "completed");
    let snapshot = Snapshot::query().filter(Snapshot::build_id.eq(build.id)).first().await?.unwrap();
    assert_eq!(snapshot.state, "added");
    Ok(())
}

#[laravel::test]
async fn the_build_that_queued_a_render_pays_for_its_pages_once_even_when_another_build_shares_it(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(pays_for_pages_once(app)).await
}

async fn pays_for_pages_once(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    // Two builds of one project send the same PDF before it's drawn: one render, waited on by both.
    waiting_build_of(&app, &token, "c1", Some("shared")).await;
    waiting_build_of(&app, &token, "c2", Some("shared")).await;
    let (render_id, claim) = claim(&app).await;
    let pages = [png(), png_of([200, 20, 30, 255])];
    let shas: Vec<String> = pages.iter().map(|p| visualci_core::sha256_hex(p)).collect();
    let urls = uploads(&app, render_id, &claim, &[&pages[0], &pages[1]]).await;
    for (sha, bytes) in shas.iter().zip(pages.iter()) {
        put(urls[sha].as_str().unwrap(), bytes.clone(), "image/png").await;
    }
    complete(&app, render_id, &claim, json!([page(&pages[0], "One"), page(&pages[1], "Two")])).await.assert_ok();
    let mut drawn = Vec::new();
    for number in [1, 2] {
        let build = Build::query().filter(Build::number.eq(number)).first().await?.unwrap();
        assert_eq!(build.state, "completed", "build {number}");
        let id = build.id;
        let references: Vec<String> = db::query!("SELECT reference FROM credit_transactions WHERE build_id = {id}")
            .select()
            .await?
            .iter()
            .map(|r| r.try_get::<Option<String>>("reference").unwrap().unwrap_or_default())
            .collect();
        drawn.push(references.join("; "));
    }
    assert!(drawn[0].contains("2 pages drawn"), "the build that queued the render pays for its pages: {}", drawn[0]);
    assert!(!drawn[1].contains("drawn"), "the build sharing it doesn't pay again: {}", drawn[1]);
    // It did share the render (its group reads the first build's row), and it was charged, with none of the pages.
    let (one, two) = (
        Build::query().filter(Build::number.eq(1)).first().await?.unwrap(),
        Build::query().filter(Build::number.eq(2)).first().await?.unwrap(),
    );
    let render_of = |id: i64| async move {
        db::query!("SELECT render_id FROM effective_snapshots WHERE build_id = {id} AND kind = 'document'")
            .scalar::<i64>()
            .await
    };
    assert_eq!(render_of(one.id).await?, Some(render_id));
    assert_eq!(render_of(two.id).await?, Some(render_id), "one render, waited on by both");
    assert_eq!(one.charged["rendered_pages"], 2, "{}", one.charged);
    assert_eq!(two.charged["rendered_pages"], 0, "charged, without the shared pages: {}", two.charged);
    assert!(!drawn[1].is_empty(), "the second build was charged at all");
    Ok(())
}

/// A render that failed (its build ran out of credits and stopped) and that a later build queues again is paid for by
/// the later build: the first was charged when it stopped, without the pages.
#[laravel::test]
async fn a_render_queued_again_by_another_build_is_paid_for_by_that_build(app: Application) -> laravel::Result<()> {
    Box::pin(queued_again(app)).await
}

async fn queued_again(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build_of(&app, &token, "c1", Some("retried")).await;
    db::query!("UPDATE renders SET state = 'failed', error = 'its build ran out of credits'").update().await?;
    db::query!("UPDATE builds SET state = 'failed' WHERE number = 1").update().await?;
    waiting_build_of(&app, &token, "c2", Some("retried")).await;
    let (render_id, claim) = claim(&app).await;
    let pages = [png()];
    let sha = visualci_core::sha256_hex(&pages[0]);
    let urls = uploads(&app, render_id, &claim, &[&pages[0]]).await;
    put(urls[&sha].as_str().unwrap(), pages[0].clone(), "image/png").await;
    complete(&app, render_id, &claim, json!([page(&pages[0], "One")])).await.assert_ok();
    let build = Build::query().filter(Build::number.eq(2)).first().await?.unwrap();
    assert_eq!(build.state, "completed");
    let id = build.id;
    let references: Vec<String> = db::query!("SELECT reference FROM credit_transactions WHERE build_id = {id}")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get::<Option<String>>("reference").unwrap().unwrap_or_default())
        .collect();
    assert!(references.join("; ").contains("1 page drawn"), "the build that queued it again pays: {references:?}");
    Ok(())
}

/// A render whose claims all expired would stay `rendering` forever: the next claim fails it, and its build goes on.
#[laravel::test]
async fn a_render_out_of_attempts_fails_and_its_build_finishes(app: Application) -> laravel::Result<()> {
    Box::pin(out_of_attempts(app)).await
}

async fn out_of_attempts(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let build_id = waiting_build(&app, &token, "c1").await;
    let (render_id, _) = claim(&app).await;
    db::query!("UPDATE renders SET attempts = 3, claimed_at = now() - interval '1 hour' WHERE id = {render_id}")
        .update()
        .await?;

    let next = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    assert_eq!(next.json()["job"], Value::Null, "nothing else to draw");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.state, "failed");
    assert_eq!(render.error.as_deref(), Some(app::domain::renders::CLAIMS_RAN_OUT));
    let pid: laravel::str::Uuid = build_id.parse().unwrap();
    let build = Build::query().filter(Build::pid.eq(pid)).first().await?.unwrap();
    assert_ne!(build.state, "processing", "the build stopped waiting");
    Ok(())
}

/// A claim's version must match a render's exactly: never a pattern.
#[laravel::test]
async fn a_claim_matches_the_renderer_version_exactly(app: Application) -> laravel::Result<()> {
    Box::pin(version_exactly(app)).await
}

async fn version_exactly(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build(&app, &token, "c1").await;
    for version in ["%", "_", "", "2", "pdfbox/140dpi/1"] {
        let r = app
            .post("/internal/renderer/claim")
            .header("authorization", RENDERER)
            .json(json!({ "renderer_version": version }))
            .await;
        assert_eq!(r.json()["job"], Value::Null, "{version:?} claims nothing");
    }
    claim(&app).await;
    Ok(())
}

/// A renderer runs untrusted PDFs, so completion trusts nothing it sends: page counts, sizes, fingerprints and text are
/// bounded, and a page image must be a PNG this render uploaded itself, never another tenant's file named by its hash.
#[laravel::test]
async fn a_completion_is_checked_before_anything_is_stored(app: Application) -> laravel::Result<()> {
    Box::pin(completion_checked(app)).await
}

async fn completion_checked(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;

    // Another tenant's PNG, already stored.
    let theirs = png_of([200, 1, 1, 255]);
    let their_sha = store.put(theirs.clone(), "image/png").await?;
    app::domain::blobs::register(&their_sha, i64::try_from(theirs.len()).unwrap(), "image/png").await?;
    db::query!("UPDATE blobs SET uploaded_at = now() WHERE sha256 = {their_sha}").update().await?;

    let refused = |r: &laravel::testing::TestResponse, what: &str| {
        assert_eq!(r.status().as_u16(), 400, "{what}: {}", r.text());
    };
    let mut commit = 0;
    let mut fresh = async || {
        commit += 1;
        let c = format!("c{commit}");
        db::query!("UPDATE renders SET state = 'done' WHERE state IN ('queued', 'rendering')").update().await.unwrap();
        waiting_build(&app, &token, &c).await;
        claim(&app).await
    };

    // Named without uploading it: refused, and the render fails.
    let (render_id, claim_token) = fresh().await;
    let r = complete(&app, render_id, &claim_token, json!([page(&theirs, "")])).await;
    refused(&r, "another tenant's PNG");
    assert!(r.text().contains("wasn't uploaded for this render"), "{}", r.text());
    assert_eq!(Render::find_or_fail(render_id).await?.state, "failed");

    // Named through the uploads, but its bytes never sent to the proof key: the render fails.
    let (render_id, claim_token) = fresh().await;
    let urls = uploads(&app, render_id, &claim_token, &[&theirs]).await;
    assert!(urls[&their_sha].as_str().unwrap().contains(&format!("proofs/{render_id}/")), "{urls}");
    let r = complete(&app, render_id, &claim_token, json!([page(&theirs, "")])).await;
    r.assert_ok();
    assert_eq!(r.json()["state"], "failed");

    // Drawn for real (the same PNG, uploaded to the proof key): done. The proof URL takes exactly the declared size.
    let (render_id, claim_token) = fresh().await;
    let urls = uploads(&app, render_id, &claim_token, &[&theirs]).await;
    let mut larger = theirs.clone();
    larger.extend_from_slice(&[0; 1024]);
    let refused_upload = reqwest::Client::new()
        .put(urls[&their_sha].as_str().unwrap())
        .header("content-type", "image/png")
        .body(larger)
        .send()
        .await
        .unwrap();
    assert!(!refused_upload.status().is_success(), "a larger body is refused: {}", refused_upload.status());
    put(urls[&their_sha].as_str().unwrap(), theirs.clone(), "image/png").await;
    let r = complete(&app, render_id, &claim_token, json!([page(&theirs, "")])).await;
    assert_eq!(r.json()["state"], "done", "{}", r.text());

    // Bounds: pages, size, fingerprints, text.
    let mine = png_of([1, 2, 200, 255]);
    let mut bad: Vec<(&str, Value)> = Vec::new();
    bad.push(("too many pages", Value::Array(vec![page(&mine, ""); 2001])));
    let mut wide = page(&mine, "");
    wide["width"] = json!(1_000_000);
    bad.push(("a page too wide", json!([wide])));
    let mut zero = page(&mine, "");
    zero["height"] = json!(0);
    bad.push(("a page with no height", json!([zero])));
    let mut fingerprint = page(&mine, "");
    fingerprint["fingerprint"] = json!("../../not-hex");
    bad.push(("a fingerprint that isn't hex", json!([fingerprint])));
    bad.push(("too much text", json!([page(&mine, &"x".repeat(300 * 1024))])));
    for (what, pages) in bad {
        let (render_id, claim_token) = fresh().await;
        let urls = uploads(&app, render_id, &claim_token, &[&mine]).await;
        if let Some(url) = urls[visualci_core::sha256_hex(&mine)].as_str() {
            put(url, mine.clone(), "image/png").await;
        }
        let r = complete(&app, render_id, &claim_token, pages).await;
        refused(&r, what);
        assert_eq!(Render::find_or_fail(render_id).await?.state, "failed", "{what}");
    }

    // More than 5,000 upload entries are refused, not cut short.
    let (render_id, claim_token) = fresh().await;
    let files: Vec<Value> =
        (0..5001).map(|i| json!({ "sha256": format!("{i:064x}"), "size": 1, "content_type": "image/png" })).collect();
    let r = app
        .post(format!("/internal/renderer/renders/{render_id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim_token)
        .json(json!({ "files": files }))
        .await;
    refused(&r, "5,001 uploads");
    Ok(())
}

/// Call an MCP tool with a project token: its answer's first text block, parsed as JSON.
async fn mcp(app: &Application, token: &str, tool: &str, args: Value) -> Value {
    let response = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }),
        )
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let body = response.json().clone();
    let result = &body["result"];
    if !result["structuredContent"].is_null() {
        return result["structuredContent"].clone();
    }
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap_or_default())
        .unwrap_or_else(|e| panic!("{tool}: {e}: {body}"))
}

/// A PDF the renderer finds it can't read or draw fails the same way on every attempt (sc-10019): reported as
/// permanent, its render is never handed out again, and a later build sending the PDF fails its snapshot at once. A
/// transient failure (a timeout) is drawn again by the next build that needs it.
#[laravel::test]
async fn a_permanent_render_failure_is_not_drawn_again(app: Application) -> laravel::Result<()> {
    Box::pin(permanent_failure(app)).await
}

async fn permanent_failure(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let fail = async |render_id: i64, claim: &str, body: Value| {
        let r = app
            .post(format!("/internal/renderer/renders/{render_id}/complete"))
            .header("authorization", RENDERER)
            .header("x-render-token", claim)
            .json(body)
            .await;
        r.assert_ok();
        assert_eq!(r.json()["state"], "failed");
    };

    // Transient: the next build sending the PDF queues it again, and a renderer draws it again.
    waiting_build_of(&app, &token, "t1", Some("slow")).await;
    let (slow, claim_token) = claim(&app).await;
    fail(slow, &claim_token, json!({ "error": "timed out after 300s" })).await;
    let (_, again) = send_build(&app, &token, "t2", Some("slow")).await;
    assert_eq!(again["state"], "processing", "a transient failure is drawn again: {again}");
    let (claimed, claim_token) = claim(&app).await;
    assert_eq!(claimed, slow, "the same render, claimed again");
    fail(claimed, &claim_token, json!({ "error": "timed out after 300s" })).await;

    // Permanent: failed at once, with its attempts used up.
    let error = "pdfbox-render failed (exit status: 4): IOException: Error: End-of-File, expected line at offset 25";
    waiting_build_of(&app, &token, "p1", Some("broken")).await;
    let (broken, claim_token) = claim(&app).await;
    fail(broken, &claim_token, json!({ "error": error, "permanent": true })).await;
    let render = Render::find_or_fail(broken).await?;
    assert_eq!(render.attempts, app::domain::renders::MAX_ATTEMPTS, "its attempts are used up");
    let first = Build::query().filter(Build::commit_sha.eq("p1")).first().await?.unwrap();
    assert_ne!(first.state, "processing", "its build stopped waiting");
    let snapshot = Snapshot::query().filter(Snapshot::build_id.eq(first.id)).first().await?.unwrap();
    assert_eq!(snapshot.state, "failed");
    assert_eq!(snapshot.error.as_deref(), Some(format!("rendering failed: {error}").as_str()));

    // A later build sending the same PDF isn't queued: its snapshot fails at once with the same reason.
    let (_, later) = send_build(&app, &token, "p2", Some("broken")).await;
    assert_ne!(later["state"], "processing", "nothing to wait for: {later}");
    let next = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    assert_eq!(next.json()["job"], Value::Null, "the broken PDF isn't handed out again");
    let second = Build::query().filter(Build::commit_sha.eq("p2")).first().await?.unwrap();
    let snapshot = Snapshot::query().filter(Snapshot::build_id.eq(second.id)).first().await?.unwrap();
    assert_eq!(snapshot.error.as_deref(), Some(format!("rendering failed: {error}").as_str()));
    Ok(())
}

/// A PDF the renderer drew anyway, not quite as written (form fields without a usable default appearance, sc-10019):
/// its warnings are kept on the render and shown with the snapshot, in get_build and get_snapshot.
#[laravel::test]
async fn a_render_drawn_with_warnings_shows_them_on_its_snapshot(app: Application) -> laravel::Result<()> {
    Box::pin(drawn_with_warnings(app)).await
}

async fn drawn_with_warnings(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build(&app, &token, "w1").await;
    let (render_id, claim_token) = claim(&app).await;
    let page_png = png();
    let sha = visualci_core::sha256_hex(&page_png);
    let urls = uploads(&app, render_id, &claim_token, &[&page_png]).await;
    put(urls[&sha].as_str().unwrap(), page_png.clone(), "image/png").await;
    let warning =
        "62 form fields drawn with a fallback default appearance (Helvetica): missing default appearance (/DA)";
    let r = app
        .post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim_token)
        .json(json!({ "pages": [page(&page_png, "Form")], "warnings": [warning, "  ", "a second\nwarning"] }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["state"], "done");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.warning.as_deref(), Some(format!("{warning}\na second warning").as_str()), "one a line");

    let build = mcp(&app, &token, "get_build", json!({ "build": 1 })).await;
    let item = build["snapshots"].as_array().and_then(|s| s.first()).cloned().unwrap_or_default();
    assert_eq!(item["state"], "added", "drawn, not failed: {build}");
    assert_eq!(item["warning"].as_str(), render.warning.as_deref(), "{build}");
    let snapshot = mcp(&app, &token, "get_snapshot", json!({ "build": 1, "name": "invoice" })).await;
    assert_eq!(snapshot["warning"].as_str(), render.warning.as_deref(), "{snapshot}");
    Ok(())
}

/// Draw the next claimed render with `pages` pages (each its own PNG) and complete it: its id.
async fn draw_next(app: &Application, pages: usize, seed: u8) -> i64 {
    let (render_id, claim_token) = claim(app).await;
    let pngs: Vec<Vec<u8>> = (0..pages).map(|i| png_of([seed, u8::try_from(i).unwrap(), 30, 255])).collect();
    let refs: Vec<&[u8]> = pngs.iter().map(Vec::as_slice).collect();
    let urls = uploads(app, render_id, &claim_token, &refs).await;
    for png in &pngs {
        if let Some(url) = urls[visualci_core::sha256_hex(png)].as_str() {
            put(url, png.clone(), "image/png").await;
        }
    }
    let listed: Vec<Value> = pngs.iter().map(|p| page(p, "")).collect();
    complete(app, render_id, &claim_token, json!(listed)).await.assert_ok();
    render_id
}

/// What build `commit` was charged, and the references of its credit transactions.
async fn charged(commit: &str) -> laravel::Result<(Value, String)> {
    let build = Build::query().filter(Build::commit_sha.eq(commit)).first().await?.unwrap();
    assert_eq!(build.state, "completed", "build {commit}");
    let id = build.id;
    let references: Vec<String> = db::query!("SELECT reference FROM credit_transactions WHERE build_id = {id}")
        .select()
        .await?
        .iter()
        .map(|r| r.try_get::<Option<String>>("reference").unwrap().unwrap_or_default())
        .collect();
    Ok((build.charged, references.join("; ")))
}

/// A base drawn again only because VisualCI's renderer version changed (the same engine and DPI) costs the build
/// nothing, and its credit history says so; the head's own pages are charged as usual. A base drawn again because the
/// project's own settings changed (here its DPI) is charged like any page (sc-10019).
#[laravel::test]
async fn a_base_redrawn_for_a_renderer_update_is_free_but_a_settings_change_is_charged(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(renderer_update_free(app)).await
}

async fn renderer_update_free(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    // Each case in a project of its own: a baseline drawn on main, then a build whose head changed.
    for (case, old_key, free) in [("u", "pdfbox/140dpi/0", true), ("s", "pdfbox/72dpi/1", false)] {
        let token = project_token().await?;
        let (first, commit) = (format!("{case}1"), format!("{case}2"));
        waiting_build_of(&app, &token, &first, Some(&format!("{case} base"))).await;
        draw_next(&app, 2, 1).await;
        assert_eq!(
            Build::query().filter(Build::commit_sha.eq(first.as_str())).first().await?.unwrap().state,
            "completed"
        );
        // The baseline was drawn by an older renderer (version 0), or with other settings (72 dpi): the base is drawn
        // again the way the head is.
        db::query!("UPDATE renders SET renderer = {old_key} WHERE state = 'done' AND renderer = 'pdfbox/140dpi/1'")
            .update()
            .await?;
        let commit = commit.as_str();
        waiting_build_of(&app, &token, commit, Some(&format!("{case} head"))).await;
        // The head's render is queued first (1 page), then the base's (2 pages).
        let head = draw_next(&app, 1, 10).await;
        let base = draw_next(&app, 2, 20).await;
        assert_eq!(Render::find_or_fail(head).await?.renderer, "pdfbox/140dpi/1");
        assert!(!Render::find_or_fail(head).await?.renderer_update, "the head's own render is never free");
        assert_eq!(Render::find_or_fail(base).await?.renderer_update, free, "{case}");
        let (charged, references) = charged(commit).await?;
        let build_id = Build::query().filter(Build::commit_sha.eq(commit)).first().await?.unwrap().id;
        let spent: i64 =
            db::query!("SELECT COALESCE(-SUM(amount), 0)::BIGINT FROM credit_transactions WHERE build_id = {build_id}")
                .scalar()
                .await?
                .unwrap_or(0);
        let charged_pages = if free { 1 } else { 3 };
        let expected =
            app::domain::processing::Usage { snapshot_checks: 1, rendered_pages: charged_pages, ..Default::default() };
        assert_eq!(spent, expected.credits(), "{commit}: {references}");
        assert_eq!(charged["rendered_pages"], charged_pages, "{charged}");
        if free {
            assert_eq!(charged["renderer_update_pages"], 2, "{charged}");
            assert!(references.contains("2 pages redrawn (renderer update, not charged)"), "{references}");
        } else {
            assert_eq!(charged["renderer_update_pages"], 0, "{charged}");
            assert!(!references.contains("renderer update"), "{references}");
        }
    }
    Ok(())
}

/// After a renderer version bump, a PDF that didn't change is drawn again for free, head and base alike: they share one
/// render, marked a renderer update because the project had the same PDF drawn by the older version. The build pays
/// only its snapshot check, and its credit history lists the pages as not charged, in a line of 0 credits. The same PDF
/// under the project's own new settings (another DPI) is charged (sc-10019).
#[laravel::test]
async fn an_unchanged_pdf_drawn_again_after_a_renderer_update_is_free(app: Application) -> laravel::Result<()> {
    Box::pin(unchanged_pdf_free(app)).await
}

async fn unchanged_pdf_free(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    // Each case in a project of its own: the same PDF on main twice, its first render under an older key.
    for (case, old_key, free) in [("n", "pdfbox/140dpi/0", true), ("d", "pdfbox/72dpi/1", false)] {
        let token = project_token().await?;
        let (first, commit, name) = (format!("{case}1"), format!("{case}2"), format!("{case} same"));
        waiting_build_of(&app, &token, &first, Some(&name)).await;
        draw_next(&app, 2, 1).await;
        // The baseline was drawn by an older renderer (version 0), or with other settings (72 dpi).
        let sha = visualci_core::sha256_hex(format!("%PDF-1.4 renderer test {name}").as_bytes());
        db::query!("UPDATE renders SET renderer = {old_key} WHERE state = 'done' AND source_blob = {sha}")
            .update()
            .await?;
        let commit = commit.as_str();
        waiting_build_of(&app, &token, commit, Some(&name)).await;
        // One render under the head's key, for head and base both.
        let render = draw_next(&app, 2, 1).await;
        let render = Render::find_or_fail(render).await?;
        assert_eq!(render.renderer, "pdfbox/140dpi/1");
        assert_eq!(render.renderer_update, free, "{case}: free only when just the renderer version changed");
        let (charged, references) = charged(commit).await?;
        let (charged_pages, free_pages) = if free { (0, 2) } else { (2, 0) };
        assert_eq!(charged["rendered_pages"], charged_pages, "{charged}");
        assert_eq!(charged["renderer_update_pages"], free_pages, "{charged}");
        let build_id = Build::query().filter(Build::commit_sha.eq(commit)).first().await?.unwrap().id;
        let rows = db::query!("SELECT amount, reference FROM credit_transactions WHERE build_id = {build_id}")
            .select()
            .await?;
        let lines: Vec<(i64, String)> = rows
            .iter()
            .map(|r| {
                let reference = r.try_get::<Option<String>>("reference").unwrap().unwrap_or_default();
                (r.try_get::<i64>("amount").unwrap(), reference)
            })
            .collect();
        let spent: i64 = -lines.iter().map(|(a, _)| a).sum::<i64>();
        let expected =
            app::domain::processing::Usage { snapshot_checks: 1, rendered_pages: charged_pages, ..Default::default() };
        assert_eq!(spent, expected.credits(), "{commit}: {references}");
        let free_line = lines
            .iter()
            .any(|(amount, r)| *amount == 0 && r.contains("2 pages redrawn (renderer update, not charged)"));
        assert_eq!(free_line, free, "{commit}: a 0-credit line for the free pages: {lines:?}");
    }
    Ok(())
}
