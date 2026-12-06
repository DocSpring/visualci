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
    // An MCP tool call stopped at its deadline is counted, by tool.
    app::mcp::record_tool_timeout("metrics_test_tool");
    let metrics = app.get("/internal/renderer/metrics").header("authorization", "Bearer metrics-test-token").await;
    metrics.assert_ok();
    assert!(metrics.text().contains("# TYPE visualci_mcp_tool_timeouts_total counter"), "{}", metrics.text());
    assert!(
        metrics.text().contains("visualci_mcp_tool_timeouts_total{tool=\"metrics_test_tool\"} 1"),
        "{}",
        metrics.text()
    );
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

/// Counts the queries the app runs while switched on.
#[derive(Clone)]
struct Queries {
    on: std::sync::Arc<std::sync::atomic::AtomicBool>,
    count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Queries {
    fn listen() -> Self {
        let q = Self { on: Default::default(), count: Default::default() };
        let listening = q.clone();
        db::listen(move |_| {
            if listening.on.load(std::sync::atomic::Ordering::SeqCst) {
                listening.count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        q
    }

    fn start(&self) {
        self.count.store(0, std::sync::atomic::Ordering::SeqCst);
        self.on.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn stop(&self) -> usize {
        self.on.store(false, std::sync::atomic::Ordering::SeqCst);
        self.count.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// `n` different PNGs, `seed` telling one set from another.
fn pngs(n: usize, seed: u8) -> Vec<Vec<u8>> {
    (0..n).map(|i| png_of([seed, (i / 256) as u8, (i % 256) as u8, 255])).collect()
}

/// Upload a render's page images, 16 at a time, and return its pages as the renderer reports them.
async fn upload_pages(app: &Application, render_id: i64, claim: &str, pngs: &[Vec<u8>]) -> Value {
    use futures_util::stream::{self, StreamExt};
    let refs: Vec<&[u8]> = pngs.iter().map(Vec::as_slice).collect();
    let urls = uploads(app, render_id, claim, &refs).await;
    stream::iter(pngs.iter().cloned())
        .map(|png| {
            let url = urls[visualci_core::sha256_hex(&png)].as_str().unwrap().to_string();
            async move { put(&url, png, "image/png").await }
        })
        .buffer_unordered(16)
        .collect::<Vec<()>>()
        .await;
    Value::Array(pngs.iter().enumerate().map(|(i, p)| page(p, &format!("Page {}", i + 1))).collect())
}

/// 5 Dec 2026: render 798's 144-page report ran past the web server's 30 s limit, because `complete` downloaded and
/// hashed every page image and updated each page's blob in the request. The request now stores the report in a few
/// statements whatever the page count, and a job checks the images.
#[laravel::test]
async fn a_report_of_many_pages_answers_at_once_and_a_job_checks_it_in_a_few_queries(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(many_pages(app)).await
}

async fn many_pages(app: Application) -> laravel::Result<()> {
    use app::jobs::finish_render::FinishRender;
    use app::jobs::process_build::ProcessBuild;
    let store = fixtures::blob_store().await?;
    let queries = Queries::listen();
    let mut in_request = Vec::new();
    let mut in_job = Vec::new();
    for (commit, n, seed) in [("c1", 3usize, 1u8), ("c2", 300, 2)] {
        // A project each, so each render wakes one build.
        let token = project_token().await?;
        waiting_build(&app, &token, commit).await;
        let (render_id, claim) = claim(&app).await;
        let pages = upload_pages(&app, render_id, &claim, &pngs(n, seed)).await;
        let jobs = laravel::queue::fake().only::<FinishRender>().only::<ProcessBuild>();

        queries.start();
        let started = std::time::Instant::now();
        let r = complete(&app, render_id, &claim, pages).await;
        let took = started.elapsed();
        in_request.push(queries.stop());
        r.assert_ok();
        assert_eq!(r.json()["state"], "verifying", "{}", r.text());
        eprintln!("complete, {n} pages: answered in {took:?}, {} queries", in_request.last().unwrap());
        assert!(took < std::time::Duration::from_secs(5), "{n} pages took {took:?}");
        jobs.assert_pushed_where::<FinishRender>(|j| j.job().render_id == render_id);
        jobs.assert_pushed_times::<ProcessBuild>(0);

        queries.start();
        let started = std::time::Instant::now();
        let finished = app::domain::renders::finish(render_id, &store).await?.expect("the render was verifying");
        let took = started.elapsed();
        in_job.push(queries.stop());
        eprintln!("finish_render, {n} pages: {took:?}, {} queries", in_job.last().unwrap());
        assert_eq!(finished.state, "done", "{:?}", finished.error);
        jobs.assert_pushed::<ProcessBuild>();

        let render = Render::find_or_fail(render_id).await?;
        assert_eq!(render.pages.as_array().map(Vec::len), Some(n));
        assert_eq!(render.pages[n - 1]["text_sha"], visualci_core::sha256_hex(format!("Page {n}").as_bytes()));
        assert!(render.report.is_none(), "the report goes once the pages are recorded");
        let shas: Vec<String> =
            render.pages.as_array().unwrap().iter().map(|p| p["image"].as_str().unwrap().to_string()).collect();
        let unchecked = db::query!(
            "SELECT COUNT(*) FROM blobs WHERE sha256 IN ({...shas}) \
               AND (uploaded_at IS NULL OR width IS NULL OR height IS NULL)"
        )
        .scalar::<i64>()
        .await?;
        assert_eq!(unchecked, Some(0), "every page image confirmed, with its size");
    }
    assert_eq!(in_request[0], in_request[1], "the request's queries don't grow with the pages: {in_request:?}");
    assert_eq!(in_job[0], in_job[1], "the job's queries don't grow with the pages: {in_job:?}");
    assert!(in_request[1] <= 10, "{in_request:?}");
    Ok(())
}

/// A renderer whose report went through but whose answer was lost (a 503 from the proxy) sends it again: it's told the
/// render's state, and nothing changes.
#[laravel::test]
async fn a_report_sent_again_after_it_went_through_changes_nothing(app: Application) -> laravel::Result<()> {
    Box::pin(report_again(app)).await
}

async fn report_again(app: Application) -> laravel::Result<()> {
    use app::jobs::finish_render::FinishRender;
    fixtures::blob_store().await?;
    let token = project_token().await?;

    // Sent again while its images are checked: one check.
    waiting_build(&app, &token, "c1").await;
    let (render_id, claim_token) = claim(&app).await;
    let pages = upload_pages(&app, render_id, &claim_token, &pngs(2, 7)).await;
    {
        let jobs = laravel::queue::fake().only::<FinishRender>();
        let first = complete(&app, render_id, &claim_token, pages.clone()).await;
        assert_eq!(first.json()["state"], "verifying");
        let again = complete(&app, render_id, &claim_token, pages.clone()).await;
        again.assert_ok();
        assert_eq!(again.json()["state"], "verifying");
        jobs.assert_pushed_times::<FinishRender>(1);
    }
    app::domain::renders::finish(render_id, &fixtures::blob_store().await?).await?;

    // Sent again once it's done, even with another body: the state, and the render as it was.
    let before = Render::find_or_fail(render_id).await?;
    assert_eq!(before.state, "done");
    for body in [pages.clone(), json!([])] {
        let again = complete(&app, render_id, &claim_token, body).await;
        again.assert_ok();
        assert_eq!(again.json()["state"], "done");
    }
    let after = Render::find_or_fail(render_id).await?;
    assert_eq!(
        (after.updated_at, after.completed_at, after.pages),
        (before.updated_at, before.completed_at, before.pages)
    );
    // Another claim's token still can't.
    complete(&app, render_id, "not-the-claim", pages).await.assert_status(401);
    Ok(())
}

/// A render whose renderer went away mid-render (restarted while reporting, render 798) is queued again by the
/// scheduler's sweep once its claim expires, whether or not a renderer is claiming, and fails once its attempts are
/// used up. A report whose check was lost is checked again, and fails after an hour. The metrics show what's overdue.
#[laravel::test]
async fn the_sweep_queues_abandoned_renders_again_and_fails_them_when_out_of_attempts(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(sweep_recovers(app)).await
}

async fn metrics(app: &Application) -> String {
    let r = app.get("/internal/renderer/metrics").header("authorization", "Bearer metrics-test-token").await;
    r.assert_ok();
    r.text()
}

async fn sweep_recovers(app: Application) -> laravel::Result<()> {
    use app::domain::renders;
    use app::jobs::finish_render::FinishRender;
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let build_id = waiting_build(&app, &token, "c1").await;
    let (render_id, old_claim) = claim(&app).await;
    assert_eq!(renders::sweep().await?.requeued, 0, "a live claim is left alone");
    db::query!("UPDATE renders SET claimed_at = now() - interval '11 minutes' WHERE id = {render_id}").update().await?;
    assert!(metrics(&app).await.contains("visualci_renders_overdue{state=\"rendering\"} 1"), "{}", metrics(&app).await);

    let swept = renders::sweep().await?;
    assert_eq!(swept.requeued, 1, "{swept:?}");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!((render.state.as_str(), render.claim_token_hash.as_deref()), ("queued", None));
    assert!(metrics(&app).await.contains("visualci_renders_overdue{state=\"rendering\"} 0"));
    // The renderer that went away can't report on it any more; the next claim takes it.
    complete(&app, render_id, &old_claim, json!([])).await.assert_status(401);
    let (again, _) = claim(&app).await;
    assert_eq!(again, render_id);
    assert_eq!(Render::find_or_fail(render_id).await?.attempts, 2);

    // Its last attempt abandoned too: it fails, and its build stops waiting.
    db::query!("UPDATE renders SET attempts = 3, claimed_at = now() - interval '11 minutes' WHERE id = {render_id}")
        .update()
        .await?;
    let swept = renders::sweep().await?;
    assert_eq!((swept.requeued, swept.out_of_attempts), (0, 1), "{swept:?}");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!((render.state.as_str(), render.error.as_deref()), ("failed", Some(renders::CLAIMS_RAN_OUT)));
    let pid: laravel::str::Uuid = build_id.parse().unwrap();
    assert_ne!(Build::query().filter(Build::pid.eq(pid)).first().await?.unwrap().state, "processing");

    // A report whose check was lost: checked again once no run holds it for 2 minutes, failed an hour after the report.
    waiting_build(&app, &token, "c2").await;
    let (render_id, claim_token) = claim(&app).await;
    let pages = upload_pages(&app, render_id, &claim_token, &pngs(1, 9)).await;
    let jobs = laravel::queue::fake().only::<FinishRender>();
    complete(&app, render_id, &claim_token, pages).await.assert_ok();
    db::query!("UPDATE renders SET reported_at = now() - interval '11 minutes' WHERE id = {render_id}")
        .update()
        .await?;
    assert!(metrics(&app).await.contains("visualci_renders_overdue{state=\"verifying\"} 1"));
    assert_eq!(renders::sweep().await?.rechecked, 1);
    jobs.assert_pushed_times::<FinishRender>(2);
    assert!(
        metrics(&app).await.contains("visualci_renders_overdue{state=\"verifying\"} 0"),
        "queued again: not overdue"
    );
    db::query!("UPDATE renders SET reported_at = now() - interval '2 hours' WHERE id = {render_id}").update().await?;
    let swept = renders::sweep().await?;
    assert_eq!((swept.unverified, swept.rechecked), (1, 0), "{swept:?}");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.state, "failed");
    assert!(render.error.as_deref().unwrap_or_default().contains("couldn't be checked"), "{:?}", render.error);
    assert_eq!(renders::sweep().await?.rechecked, 0);
    Ok(())
}

/// A deleted project's render is never drawn: claims skip it and the sweep fails it saying why, its builds stop
/// waiting, and it isn't counted as a renderer failure. `/status` and the overdue gauges leave deleted projects out
/// (5 Dec 2026: render 798's project was deleted while it was being drawn, and its build tripped
/// `oldest_processing_seconds`).
#[laravel::test]
async fn a_deleted_projects_renders_fail_and_are_left_out_of_the_alerts(app: Application) -> laravel::Result<()> {
    Box::pin(deleted_project(app)).await
}

async fn deleted_project(app: Application) -> laravel::Result<()> {
    use app::domain::renders;
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let build_id = waiting_build(&app, &token, "c1").await;
    let pid: laravel::str::Uuid = build_id.parse().unwrap();
    let build = Build::query().filter(Build::pid.eq(pid)).first().await?.unwrap();
    let project_id = build.project_id;
    db::query!(
        "UPDATE builds SET finalized_at = now() - interval '7 hours', created_at = now() - interval '7 hours' \
         WHERE project_id = {project_id}"
    )
    .update()
    .await?;
    db::query!("UPDATE renders SET created_at = now() - interval '7 hours' WHERE project_id = {project_id}")
        .update()
        .await?;
    // Live, the stuck build counts.
    assert!(metrics(&app).await.contains("visualci_builds_processing_overdue 1"), "{}", metrics(&app).await);
    db::query!("UPDATE projects SET deleted_at = now() WHERE id = {project_id}").update().await?;
    let status = app.get("/status").await.json().clone();
    assert!(status["oldest_processing_seconds"].as_i64().unwrap() < 3600, "{status}");
    assert!(status["oldest_render_seconds"].as_i64().unwrap() < 3600, "{status}");
    assert!(metrics(&app).await.contains("visualci_builds_processing_overdue 0"), "{}", metrics(&app).await);

    // The next claim hands out nothing, and the sweep fails it.
    let next = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    assert_eq!(next.json()["job"], Value::Null, "a deleted project's render isn't drawn");
    assert_eq!(renders::sweep().await?.project_deleted, 1);
    let render = Render::query().filter(Render::project_id.eq(project_id)).first().await?.unwrap();
    assert_eq!((render.state.as_str(), render.error.as_deref()), ("failed", Some(renders::PROJECT_DELETED)));
    assert_ne!(Build::find_or_fail(build.id).await?.state, "processing", "its build stopped waiting");
    let text = metrics(&app).await;
    assert!(text.contains("visualci_renders_finished_24h{state=\"failed\"} 0"), "not a renderer failure: {text}");

    // Render 798's case: deleted while being drawn, its claim abandoned. The sweep fails it.
    let token = project_token().await?;
    waiting_build(&app, &token, "c2").await;
    let (render_id, _) = claim(&app).await;
    let deleted = Render::find_or_fail(render_id).await?.project_id;
    db::query!("UPDATE projects SET deleted_at = now() WHERE id = {deleted}").update().await?;
    db::query!("UPDATE renders SET claimed_at = now() - interval '11 minutes' WHERE id = {render_id}").update().await?;
    assert!(metrics(&app).await.contains("visualci_renders_overdue{state=\"rendering\"} 0"), "deleted: left out");
    let swept = renders::sweep().await?;
    assert_eq!((swept.project_deleted, swept.requeued), (1, 0), "{swept:?}");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!((render.state.as_str(), render.error.as_deref()), ("failed", Some(renders::PROJECT_DELETED)));
    Ok(())
}

/// A render whose report is being checked: its id, after `complete` (with `renders.finish` held back by `jobs`).
async fn verifying_render(app: &Application, token: &str, commit: &str, pngs: &[Vec<u8>]) -> (i64, String) {
    waiting_build(app, token, commit).await;
    let (render_id, claim_token) = claim(app).await;
    let pages = upload_pages(app, render_id, &claim_token, pngs).await;
    let r = complete(app, render_id, &claim_token, pages).await;
    assert_eq!(r.json()["state"], "verifying", "{}", r.text());
    (render_id, claim_token)
}

/// The check reads the proofs without deleting them, so a run that stopped part-way (a 5xx, a deploy, its timeout) and
/// is tried again still finds them; they go once the render is done.
#[laravel::test]
async fn a_check_tried_again_after_stopping_part_way_still_finds_the_proofs(app: Application) -> laravel::Result<()> {
    Box::pin(proofs_kept(app)).await
}

async fn proofs_kept(app: Application) -> laravel::Result<()> {
    use app::domain::renders;
    use app::jobs::finish_render::FinishRender;
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    // Already stored (another tenant's), so the render uploads it to a proof key.
    let theirs = png_of([90, 1, 1, 255]);
    let sha = store.put(theirs.clone(), "image/png").await?;
    app::domain::blobs::register(&sha, i64::try_from(theirs.len()).unwrap(), "image/png").await?;
    db::query!("UPDATE blobs SET uploaded_at = now() WHERE sha256 = {sha}").update().await?;
    let jobs = laravel::queue::fake().only::<FinishRender>();
    let (render_id, _) = verifying_render(&app, &token, "c1", &[theirs]).await;
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.uploads[&sha], "proof");
    let pages: Vec<renders::RenderPage> = serde_json::from_value(render.report.clone().unwrap()["pages"].clone())?;

    // A run read the proofs and stopped before writing anything, twice.
    for _ in 0..2 {
        assert_eq!(renders::check_images(&store, &render, &pages).await?, None);
    }
    let finished = renders::finish(render_id, &store).await?.expect("finished");
    assert_eq!(finished.state, "done", "{:?}", finished.error);
    let key = renders::proof_key(render_id, &sha);
    assert_eq!(store.verify_object(&key, &sha).await?, None, "the proof goes once the render is done");
    drop(jobs);
    Ok(())
}

/// Two runs at once (the sweep's and a retry): one checks the render, the other finds it held and does nothing.
#[laravel::test]
async fn two_checks_at_once_finish_a_render_once(app: Application) -> laravel::Result<()> {
    Box::pin(two_at_once(app)).await
}

async fn two_at_once(app: Application) -> laravel::Result<()> {
    use app::domain::renders;
    use app::jobs::finish_render::FinishRender;
    use app::jobs::process_build::ProcessBuild;
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let finish_jobs = laravel::queue::fake().only::<FinishRender>();
    let (render_id, _) = verifying_render(&app, &token, "c1", &pngs(3, 11)).await;
    drop(finish_jobs);
    let wakes = laravel::queue::fake().only::<FinishRender>().only::<ProcessBuild>();
    let (one, two) = tokio::join!(renders::finish(render_id, &store), renders::finish(render_id, &store));
    let finished: Vec<Render> = [one?, two?].into_iter().flatten().collect();
    assert_eq!(finished.len(), 1, "one run finished it");
    assert_eq!(finished[0].state, "done");
    assert!(!wakes.pushed::<ProcessBuild>().is_empty(), "its build was woken");
    // A held render isn't taken by another run either.
    db::query!(
        "UPDATE renders SET state = 'verifying', finishing_until = now() + interval '1 minute' WHERE id = {render_id}"
    )
    .update()
    .await?;
    assert!(renders::finish(render_id, &store).await?.is_none(), "held by a run");
    Ok(())
}

/// The sweep queues a lost check again at most once per `VERIFY_RECHECK_SECONDS`, and never while a run holds it.
#[laravel::test]
async fn the_sweep_queues_a_lost_check_again_once_per_interval(app: Application) -> laravel::Result<()> {
    Box::pin(recheck_once(app)).await
}

async fn recheck_once(app: Application) -> laravel::Result<()> {
    use app::domain::renders;
    use app::jobs::finish_render::FinishRender;
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let jobs = laravel::queue::fake().only::<FinishRender>();
    let (render_id, _) = verifying_render(&app, &token, "c1", &pngs(1, 12)).await;
    assert_eq!(renders::sweep().await?.rechecked, 0, "just reported");
    db::query!("UPDATE renders SET reported_at = now() - interval '3 minutes' WHERE id = {render_id}").update().await?;
    // Minute after minute: queued again once.
    for _ in 0..3 {
        renders::sweep().await?;
    }
    jobs.assert_pushed_times::<FinishRender>(2);
    // Two minutes on, again.
    db::query!("UPDATE renders SET verify_checked_at = now() - interval '3 minutes' WHERE id = {render_id}")
        .update()
        .await?;
    assert_eq!(renders::sweep().await?.rechecked, 1);
    jobs.assert_pushed_times::<FinishRender>(3);
    // Not while a run holds it.
    db::query!(
        "UPDATE renders SET verify_checked_at = now() - interval '3 minutes', \
           finishing_until = now() + interval '1 minute' WHERE id = {render_id}"
    )
    .update()
    .await?;
    assert_eq!(renders::sweep().await?.rechecked, 0, "a run holds it");
    jobs.assert_pushed_times::<FinishRender>(3);
    // Nor given up on while a run holds it, even an hour on.
    db::query!("UPDATE renders SET reported_at = now() - interval '2 hours' WHERE id = {render_id}").update().await?;
    assert_eq!(renders::sweep().await?.unverified, 0, "a run holds it");
    assert_eq!(Render::find_or_fail(render_id).await?.state, "verifying");
    Ok(())
}

/// A check that keeps failing (the blob store down) is tried again, and its last try fails the render saying why.
#[laravel::test]
async fn a_check_failing_on_its_last_try_fails_the_render(app: Application) -> laravel::Result<()> {
    Box::pin(last_try(app)).await
}

async fn last_try(app: Application) -> laravel::Result<()> {
    use app::jobs::finish_render::{self, FinishRender};
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let jobs = laravel::queue::fake().only::<FinishRender>();
    let (render_id, _) = verifying_render(&app, &token, "c1", &pngs(2, 13)).await;
    let mut settings = laravel::config().section::<app::config::Storage>().clone();
    settings.endpoint = "http://127.0.0.1:1".to_string();
    settings.public_endpoint = None;
    let down = app::storage::BlobStore::new(&settings)?;

    assert!(finish_render::run(render_id, &down, false).await.is_err(), "tried again");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!((render.state.as_str(), render.finishing_until), ("verifying", None), "let go for the retry");
    finish_render::run(render_id, &down, true).await?;
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.state, "failed");
    assert!(render.error.as_deref().unwrap_or_default().contains("couldn't be checked"), "{:?}", render.error);
    drop(jobs);
    Ok(())
}

/// A render failed by someone else meanwhile (its project deleted while its report was checked, or a new claim taking
/// it) is never overwritten by a late write: a check finishing, or an error report from the claim before.
#[laravel::test]
async fn late_writes_never_overwrite_a_render_that_moved_on(app: Application) -> laravel::Result<()> {
    Box::pin(late_writes(app)).await
}

async fn late_writes(app: Application) -> laravel::Result<()> {
    use app::domain::renders::{self, Guard};
    use app::jobs::finish_render::FinishRender;
    let store = fixtures::blob_store().await?;

    // Deleted while verifying: the sweep fails it, and the check that was running finds it moved on.
    let token = project_token().await?;
    let jobs = laravel::queue::fake().only::<FinishRender>();
    let (render_id, _) = verifying_render(&app, &token, "c1", &pngs(1, 14)).await;
    let seen = Render::find_or_fail(render_id).await?;
    let project_id = seen.project_id;
    db::query!("UPDATE projects SET deleted_at = now() WHERE id = {project_id}").update().await?;
    assert_eq!(renders::sweep().await?.project_deleted, 1);
    assert!(renders::fail(&seen, Guard::Verifying, "a late check").await?.is_none());
    assert!(renders::finish(render_id, &store).await?.is_none());
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!((render.state.as_str(), render.error.as_deref()), ("failed", Some(renders::PROJECT_DELETED)));
    drop(jobs);

    // An error report from a claim the sweep dropped, after another renderer claimed the render.
    let token = project_token().await?;
    waiting_build(&app, &token, "c2").await;
    let (render_id, old_claim) = claim(&app).await;
    let as_seen_then = Render::find_or_fail(render_id).await?;
    let old_hash = as_seen_then.claim_token_hash.clone().unwrap();
    db::query!("UPDATE renders SET claimed_at = now() - interval '11 minutes' WHERE id = {render_id}").update().await?;
    renders::sweep().await?;
    let (again, _) = claim(&app).await;
    assert_eq!(again, render_id);
    assert!(renders::fail(&as_seen_then, Guard::Claim(&old_hash), "late error").await?.is_none());
    let r = app
        .post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &old_claim)
        .json(json!({ "error": "late error" }))
        .await;
    r.assert_status(401);
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!((render.state.as_str(), render.error.as_deref()), ("rendering", None), "the new claim keeps it");
    Ok(())
}

/// A run that wrote the render's outcome and then failed to wake its builds (the queue down) is tried again: the retry
/// finds the render finished and wakes them.
#[laravel::test]
async fn a_retry_after_the_outcome_was_written_still_wakes_the_builds(app: Application) -> laravel::Result<()> {
    Box::pin(wake_on_retry(app)).await
}

async fn wake_on_retry(app: Application) -> laravel::Result<()> {
    use app::domain::renders;
    use app::jobs::finish_render::FinishRender;
    use app::jobs::process_build::ProcessBuild;
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let finish_jobs = laravel::queue::fake().only::<FinishRender>();
    let (render_id, _) = verifying_render(&app, &token, "c1", &pngs(1, 15)).await;
    drop(finish_jobs);
    // The outcome written, the builds never woken.
    db::query!(
        "UPDATE renders SET state = 'done', pages = report->'pages', report = NULL, completed_at = now() \
         WHERE id = {render_id}"
    )
    .update()
    .await?;
    let wakes = laravel::queue::fake().only::<FinishRender>().only::<ProcessBuild>();
    assert!(renders::finish(render_id, &store).await?.is_none(), "nothing left to check");
    let build_id = db::query!("SELECT build_id FROM snapshots WHERE render_id = {render_id}").scalar::<i64>().await?;
    wakes.assert_pushed_where::<ProcessBuild>(|j| Some(j.job().build_id) == build_id);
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

/// A base whose PDF was never uploaded (its fingerprint was already drawn, so the server skipped the upload) is redrawn
/// after a renderer update from the stored copy an earlier render used, not from the file the store never had; and a
/// redraw that failed on the missing file gets fresh attempts once that copy is found (incident, 6 Dec 2026).
#[laravel::test]
async fn a_base_whose_pdf_was_never_uploaded_is_redrawn_from_a_stored_copy(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    waiting_build_of(&app, &token, "x1", Some("x base")).await;
    draw_next(&app, 1, 1).await;
    let stored = visualci_core::sha256_hex(b"%PDF-1.4 renderer test x base");
    // The baseline names a file with the same content that was never stored, and was drawn by an older renderer.
    let missing = visualci_core::sha256_hex(b"never uploaded");
    db::query!("INSERT INTO blobs (sha256, size, content_type) VALUES ({missing}, 1, 'application/pdf')")
        .insert()
        .await?;
    db::query!("UPDATE snapshots SET source_blob = {missing} WHERE source_blob = {stored}").update().await?;
    db::query!("UPDATE renders SET renderer = 'pdfbox/140dpi/0' WHERE source_blob = {stored}").update().await?;
    let redraw = async || {
        Render::query()
            .filter(Render::source_fingerprint.eq(stored.as_str()) & Render::renderer.eq("pdfbox/140dpi/1"))
            .first()
            .await
    };
    waiting_build_of(&app, &token, "x2", Some("x2")).await;
    draw_next(&app, 1, 2).await; // the head: its base is redrawn after it
    let base = redraw().await?.expect("the base is queued for a redraw");
    assert_eq!(base.source_blob, stored, "drawn from the stored copy");
    // A redraw that failed reading the missing file, its attempts used up, is drawn again from the stored copy.
    let id = base.id;
    db::query!("UPDATE renders SET state = 'failed', attempts = 3, source_blob = {missing} WHERE id = {id}")
        .update()
        .await?;
    waiting_build_of(&app, &token, "x3", Some("x3")).await;
    draw_next(&app, 1, 3).await; // the head: its base is redrawn after it
    let base = redraw().await?.expect("still there");
    assert_eq!((base.state.as_str(), base.source_blob.as_str()), ("queued", stored.as_str()));
    assert_eq!(base.attempts, 0, "fresh attempts for the stored copy");
    Ok(())
}
