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
    let waiting = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await.json().clone();
    assert_eq!(waiting["state"], "processing", "waiting for its render");
    id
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

    // A report whose check was lost: checked again after 10 minutes, failed after an hour.
    waiting_build(&app, &token, "c2").await;
    let (render_id, claim_token) = claim(&app).await;
    let pages = upload_pages(&app, render_id, &claim_token, &pngs(1, 9)).await;
    let jobs = laravel::queue::fake().only::<FinishRender>();
    complete(&app, render_id, &claim_token, pages).await.assert_ok();
    db::query!("UPDATE renders SET updated_at = now() - interval '11 minutes' WHERE id = {render_id}").update().await?;
    assert!(metrics(&app).await.contains("visualci_renders_overdue{state=\"verifying\"} 1"));
    assert_eq!(renders::sweep().await?.rechecked, 1);
    jobs.assert_pushed_times::<FinishRender>(2);
    db::query!("UPDATE renders SET updated_at = now() - interval '2 hours' WHERE id = {render_id}").update().await?;
    let swept = renders::sweep().await?;
    assert_eq!((swept.unverified, swept.rechecked), (1, 0), "{swept:?}");
    let render = Render::find_or_fail(render_id).await?;
    assert_eq!(render.state, "failed");
    assert!(render.error.as_deref().unwrap_or_default().contains("couldn't be checked"), "{:?}", render.error);
    assert_eq!(renders::sweep().await?.rechecked, 0);
    Ok(())
}

/// A deleted project's render is never drawn: the next claim, or the sweep, fails it saying why, its builds stop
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

    // The next claim hands out nothing, and fails it.
    let next = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    assert_eq!(next.json()["job"], Value::Null, "a deleted project's render isn't drawn");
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
