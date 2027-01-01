//! Snapshots sent by their file's SHA-256 alone (sc-8999): the server answers known or unknown per file, computes an
//! image's pixel fingerprint and a PDF's fingerprint (from its renderer) for new files, keeps a re-encoded file as its
//! own blob with the same fingerprint, and registers known files in the same few queries however many there are.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use app::models::{Blob, Build, Render, Snapshot};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const RENDERER: &str = "Bearer renderer-test-token";

async fn project_token() -> laravel::Result<String> {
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
    Ok(token)
}

/// A 16x16 PNG of one colour, as RGBA.
fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// The same pixels as [`png`], encoded differently (RGB, no alpha channel): other bytes, the same fingerprint, as after
/// a browser upgrade.
fn reencoded(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbImage::from_pixel(16, 16, image::Rgb(rgb));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

fn pixel_fingerprint(bytes: &[u8]) -> String {
    visualci_core::image_hash::fingerprint_bytes(bytes).expect("an image")
}

async fn put(url: &str, bytes: Vec<u8>, content_type: &str) {
    let r = app::testing::fixtures::upload(url, content_type, bytes).await;
    assert!(r.status().is_success(), "uploading: {}", r.status());
}

async fn create(app: &Application, token: &str, commit: &str, parent: &str) -> String {
    let created = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "commit": commit, "branch": "main", "parent_commits": [parent] }))
        .await;
    created.assert_ok();
    created.json()["id"].as_str().unwrap().to_string()
}

/// Register these snapshots (each with its bytes) and upload the files the server asks for. Returns the answer.
async fn register(app: &Application, token: &str, id: &str, snapshots: Vec<(Value, Vec<u8>)>) -> Value {
    let (params, files): (Vec<Value>, Vec<Vec<u8>>) = snapshots.into_iter().unzip();
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "snapshots": params }))
        .await;
    registered.assert_ok();
    let answer = registered.json().clone();
    for (a, bytes) in answer["snapshots"].as_array().unwrap().iter().zip(files) {
        if let Some(url) = a["upload_url"].as_str() {
            put(url, bytes, a["content_type"].as_str().unwrap()).await;
        }
    }
    answer
}

async fn finalize(app: &Application, token: &str, id: &str) -> Value {
    let done =
        app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", format!("Bearer {token}")).await;
    done.assert_ok();
    done.json().clone()
}

/// An image snapshot as a CLI that doesn't decode sends it: no fingerprint.
fn image_by_sha(name: &str, bytes: &[u8]) -> (Value, Vec<u8>) {
    let params = json!({
        "name": name, "kind": "image", "sha256": visualci_core::sha256_hex(bytes), "size": bytes.len(),
        "content_type": "image/png"
    });
    (params, bytes.to_vec())
}

fn upload_urls(answer: &Value) -> Vec<bool> {
    answer["snapshots"].as_array().unwrap().iter().map(|s| s["upload_url"].is_string()).collect()
}

async fn snapshot(number: i32, name: &str) -> laravel::Result<Snapshot> {
    let build = Build::query().filter(Build::number.eq(number)).first().await?.expect("the build");
    Ok(app::domain::snapshots::named_in_build(build.id, name).await?.into_iter().next().expect("the snapshot"))
}

#[laravel::test]
async fn a_known_file_needs_no_upload_and_an_unknown_one_does(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let (known, unknown) = (png([1, 2, 3]), png([4, 5, 6]));
    app::domain::blobs::put(&store, known.clone(), "image/png").await?;
    let id = create(&app, &token, "c1", "c0").await;
    let answer = register(&app, &token, &id, vec![image_by_sha("known", &known), image_by_sha("new", &unknown)]).await;
    assert_eq!(upload_urls(&answer), vec![false, true], "{answer}");
    // Neither file has a fingerprint yet: processing computes them once the files have arrived.
    assert_eq!(snapshot(1, "known").await?.source_fingerprint, "");
    let done = finalize(&app, &token, &id).await;
    assert_eq!(done["state"], "completed", "{done}");
    for (name, bytes) in [("known", &known), ("new", &unknown)] {
        let s = snapshot(1, name).await?;
        assert_eq!((s.state.as_str(), s.source_fingerprint.clone()), ("added", pixel_fingerprint(bytes)), "{name}");
        let blob = Blob::find(visualci_core::sha256_hex(bytes)).await?.expect("the blob");
        assert_eq!(blob.pixel_fingerprint, Some(pixel_fingerprint(bytes)), "{name}: kept on the blob");
    }
    Ok(())
}

/// A file another run sent seconds ago, before any build naming it was processed, isn't asked for again (sc-11751);
/// one an earlier request registered but never sent still is.
#[laravel::test]
async fn a_file_another_run_just_sent_needs_no_upload(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let (sent, unsent) = (png([9, 8, 7]), png([7, 8, 9]));
    let files = || vec![image_by_sha("sent", &sent), image_by_sha("unsent", &unsent)];
    let first = create(&app, &token, "c1", "c0").await;
    // `register` uploads both; the first run's build isn't finalized, so nothing has confirmed either. One never
    // reached the store (its client stopped).
    assert_eq!(upload_urls(&register(&app, &token, &first, files()).await), vec![true, true]);
    let shas = [visualci_core::sha256_hex(&sent), visualci_core::sha256_hex(&unsent)];
    store.delete(&shas[1]).await?;
    db::query!("UPDATE blobs SET updated_at = updated_at - interval '2 seconds' WHERE sha256 IN ({...shas})")
        .update()
        .await?;
    let second = create(&app, &token, "c2", "c0").await;
    let answer = register(&app, &token, &second, files()).await;
    assert_eq!(upload_urls(&answer), vec![false, true], "{answer}");
    let blob = |i: usize| Blob::find(shas[i].clone());
    assert!(blob(0).await?.expect("the blob").uploaded_at.is_some(), "confirmed at registration");
    assert!(blob(1).await?.expect("the blob").uploaded_at.is_none());
    Ok(())
}

#[laravel::test]
async fn the_server_fingerprints_a_new_image_and_a_later_run_matches_it_by_hash(
    app: Application,
) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let red = png([255, 0, 0]);

    let id = create(&app, &token, "c1", "c0").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![image_by_sha("home", &red)]).await), vec![true]);
    let first = finalize(&app, &token, &id).await;
    assert_eq!(first["state"], "completed", "{first}");

    // The same file again: no upload, its fingerprint is filled in at registration, and it compares unchanged.
    let id = create(&app, &token, "c2", "c1").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![image_by_sha("home", &red)]).await), vec![false]);
    assert_eq!(snapshot(2, "home").await?.source_fingerprint, pixel_fingerprint(&red));
    let second = finalize(&app, &token, &id).await;
    assert_eq!((second["state"].as_str(), second["conclusion"].as_str()), (Some("completed"), Some("unchanged")));
    Ok(())
}

/// A phone's full-page screenshot, 375 x 71,067 (user:20's build 151): a page of grey stripes, with a band near the
/// bottom in red when `changed`.
fn phone_page(changed: bool) -> Vec<u8> {
    let image =
        image::RgbImage::from_fn(375, 71_067, |x, y| match (changed && (70_000..70_040).contains(&y), y % 40) {
            (true, _) if x < 200 => image::Rgb([220, 30, 30]),
            (_, 0..=9) => image::Rgb([90, 90, 90]),
            _ => image::Rgb([255, 255, 255]),
        });
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// Taller than JPEG's 65,535 a side but far inside the pixel limit: fingerprinted, then compared with the next run's.
#[laravel::test]
async fn a_phone_screenshot_taller_than_jpeg_allows_is_compared(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (page, changed) = (phone_page(false), phone_page(true));
    let id = create(&app, &token, "c1", "c0").await;
    register(&app, &token, &id, vec![image_by_sha("home", &page)]).await;
    let first = finalize(&app, &token, &id).await;
    assert_eq!(first["state"], "completed", "{first}");
    let home = snapshot(1, "home").await?;
    assert_eq!((home.state.as_str(), home.error), ("added", None));
    assert_eq!(home.source_fingerprint, pixel_fingerprint(&page));

    let id = create(&app, &token, "c2", "c1").await;
    register(&app, &token, &id, vec![image_by_sha("home", &changed)]).await;
    let second = finalize(&app, &token, &id).await;
    assert_eq!((second["state"].as_str(), second["conclusion"].as_str()), (Some("completed"), Some("changes")));
    let home = snapshot(2, "home").await?;
    assert_eq!((home.state.as_str(), home.error), ("changed", None));
    let page = app::models::SnapshotPage::query()
        .filter(app::models::SnapshotPage::snapshot_id.eq(home.id))
        .first()
        .await?
        .expect("its page");
    let diff = app::models::Diff::find_or_fail(page.diff_id.expect("a diff")).await?;
    assert_eq!(diff.changed_pixels, 200 * 40, "the red band near the bottom");
    assert!(diff.overlay_blob.is_some(), "an overlay to show");
    Ok(())
}

#[laravel::test]
async fn a_reencoded_image_is_its_own_blob_with_the_same_fingerprint(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (before, after) = (png([0, 120, 200]), reencoded([0, 120, 200]));
    assert_ne!(before, after, "the re-encoded file has other bytes");
    assert_eq!(pixel_fingerprint(&before), pixel_fingerprint(&after), "and the same pixels");

    let id = create(&app, &token, "c1", "c0").await;
    register(&app, &token, &id, vec![image_by_sha("home", &before)]).await;
    finalize(&app, &token, &id).await;

    // The browser was upgraded: new bytes, uploaded and kept under their own hash, compared unchanged.
    let id = create(&app, &token, "c2", "c1").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![image_by_sha("home", &after)]).await), vec![true]);
    let second = finalize(&app, &token, &id).await;
    assert_eq!((second["state"].as_str(), second["conclusion"].as_str()), (Some("completed"), Some("unchanged")));
    let (old, new) = (visualci_core::sha256_hex(&before), visualci_core::sha256_hex(&after));
    let blobs = Blob::query().filter(Blob::sha256.is_in(vec![old.clone(), new.clone()])).get().await?;
    assert_eq!(blobs.len(), 2, "both files are kept");
    assert!(blobs.iter().all(|b| b.pixel_fingerprint == Some(pixel_fingerprint(&before))), "with one fingerprint");

    // Later runs send the new bytes: matched by their hash, with no upload.
    let id = create(&app, &token, "c3", "c2").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![image_by_sha("home", &after)]).await), vec![false]);
    let third = finalize(&app, &token, &id).await;
    assert_eq!(third["conclusion"], "unchanged", "{third}");
    Ok(())
}

#[laravel::test]
async fn a_fingerprint_sent_with_the_file_is_still_used(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let green = png([0, 200, 0]);
    let with_fingerprint = |name: &str| {
        let (mut params, bytes) = image_by_sha(name, &green);
        params["fingerprint"] = json!(pixel_fingerprint(&green));
        (params, bytes)
    };
    let id = create(&app, &token, "c1", "c0").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![with_fingerprint("home")]).await), vec![true]);
    assert_eq!(snapshot(1, "home").await?.source_fingerprint, pixel_fingerprint(&green));
    assert_eq!(finalize(&app, &token, &id).await["state"], "completed");
    let id = create(&app, &token, "c2", "c1").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![with_fingerprint("home")]).await), vec![false]);
    assert_eq!(finalize(&app, &token, &id).await["conclusion"], "unchanged");

    // A fingerprint that isn't a hex SHA-256 is still refused.
    let id = create(&app, &token, "c3", "c2").await;
    let (mut bad, _) = image_by_sha("home", &green);
    bad["fingerprint"] = json!("nope");
    let refused = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "snapshots": [bad] }))
        .await;
    refused.assert_status(400);
    assert!(refused.text().contains("sha256 and fingerprint must be lowercase hex"), "{}", refused.text());
    Ok(())
}

/// Count every query the app runs while `counting` is set.
fn count_queries() -> (Arc<AtomicBool>, Arc<AtomicUsize>) {
    let (counting, count) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
    let (on, n) = (counting.clone(), count.clone());
    db::listen(move |_| {
        if on.load(Ordering::SeqCst) {
            n.fetch_add(1, Ordering::SeqCst);
        }
    });
    (counting, count)
}

#[laravel::test]
async fn registering_known_files_takes_the_same_queries_for_ten_or_a_hundred(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let files: Vec<Vec<u8>> = (0..100u8).map(|i| png([i, 255 - i, 7])).collect();
    for bytes in &files {
        let blob = app::domain::blobs::put(&store, bytes.clone(), "image/png").await?;
        app::domain::blobs::image_info(blob, &store).await?;
    }
    let (counting, count) = count_queries();
    let mut queries = Vec::new();
    for (n, commit) in [(10, "c1"), (100, "c2")] {
        let id = create(&app, &token, commit, "c0").await;
        let snapshots: Vec<(Value, Vec<u8>)> =
            files.iter().take(n).enumerate().map(|(i, b)| image_by_sha(&format!("suite/{i:03}"), b)).collect();
        count.store(0, Ordering::SeqCst);
        counting.store(true, Ordering::SeqCst);
        let answer = register(&app, &token, &id, snapshots).await;
        counting.store(false, Ordering::SeqCst);
        assert_eq!(upload_urls(&answer), vec![false; n], "every file is known");
        queries.push(count.load(Ordering::SeqCst));
    }
    println!("registering 10 known files: {} queries; 100: {}", queries[0], queries[1]);
    assert_eq!(queries[0], queries[1], "the query count doesn't grow with the number of snapshots");
    assert!(queries[1] < 20, "{} queries", queries[1]);
    // Their fingerprints came from the blobs, at registration.
    let s = snapshot(2, "suite/099").await?;
    assert_eq!(s.source_fingerprint, pixel_fingerprint(&files[99]));
    Ok(())
}

// PDFs: the renderer computes the fingerprint from the file in its sandbox, and reports it when it completes.

/// A PDF document snapshot sent by its hash alone.
fn pdf_by_sha(name: &str, bytes: &[u8]) -> (Value, Vec<u8>) {
    let params = json!({
        "name": name, "kind": "document", "sha256": visualci_core::sha256_hex(bytes), "size": bytes.len(),
        "content_type": "application/pdf"
    });
    (params, bytes.to_vec())
}

/// Claim the next render, upload its one page and complete it, reporting `document_fingerprint`. Returns its id.
async fn render_next(app: &Application, page_png: &[u8], document_fingerprint: &str) -> i64 {
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    claimed.assert_ok();
    let job = claimed.json()["job"].clone();
    let (id, claim) = (job["id"].as_i64().expect("a render to claim"), job["token"].as_str().unwrap().to_string());
    let sha = visualci_core::sha256_hex(page_png);
    let uploads = app
        .post(format!("/internal/renderer/renders/{id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "files": [{ "sha256": sha, "size": page_png.len(), "content_type": "image/png" }] }))
        .await;
    uploads.assert_ok();
    if let Some(url) = uploads.json()["upload_urls"][&sha].as_str() {
        put(url, page_png.to_vec(), "image/png").await;
    }
    let page = json!({
        "image": sha, "image_fingerprint": pixel_fingerprint(page_png), "fingerprint": "e".repeat(64),
        "width": 16, "height": 16, "text": "Invoice"
    });
    let done = app
        .post(format!("/internal/renderer/renders/{id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "pages": [page], "document_fingerprint": document_fingerprint }))
        .await;
    done.assert_ok();
    assert_eq!(done.json()["state"], "done");
    id
}

#[laravel::test]
async fn the_renderer_fingerprints_a_pdf_and_later_runs_match_it_by_hash(app: Application) -> laravel::Result<()> {
    Box::pin(pdf_fingerprints(app)).await
}

async fn pdf_fingerprints(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let page = png([30, 30, 30]);
    // What the PDF draws, the same in both files: only the bytes (a creation date) differ.
    let drawn = "d".repeat(64);
    let (pdf, pdf_again) = (b"%PDF-1.4 invoice, made Monday".to_vec(), b"%PDF-1.4 invoice, made Tuesday".to_vec());
    let (sha, sha_again) = (visualci_core::sha256_hex(&pdf), visualci_core::sha256_hex(&pdf_again));

    // #1: a new file is uploaded and drawn under its own hash; the renderer reports its fingerprint, which the blob,
    // the render and the snapshot take.
    let id = create(&app, &token, "c1", "c0").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![pdf_by_sha("invoice", &pdf)]).await), vec![true]);
    assert_eq!(finalize(&app, &token, &id).await["state"], "processing", "waiting for its render");
    let queued = Render::query().first().await?.expect("a render");
    assert_eq!(queued.source_fingerprint, sha, "drawn under the file's hash");
    let render_id = render_next(&app, &page, &drawn).await;
    assert_eq!(Blob::find(sha.clone()).await?.and_then(|b| b.pdf_fingerprint), Some(drawn.clone()));
    assert_eq!(Render::find_or_fail(render_id).await?.source_fingerprint, drawn, "the render moved to its fingerprint");
    let first = snapshot(1, "invoice").await?;
    assert_eq!((first.state.as_str(), first.source_fingerprint.as_str()), ("added", drawn.as_str()));

    // #2: the same file: no upload, the render found by the blob's fingerprint, unchanged.
    let id = create(&app, &token, "c2", "c1").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![pdf_by_sha("invoice", &pdf)]).await), vec![false]);
    let second = snapshot(2, "invoice").await?;
    assert_eq!((second.source_fingerprint.as_str(), second.render_id), (drawn.as_str(), Some(render_id)));
    assert_eq!(finalize(&app, &token, &id).await["conclusion"], "unchanged");

    // #3: the same drawing in other bytes: uploaded and kept as its own blob, drawn once under its hash (the project
    // already has a render under the fingerprint, which stays), and unchanged.
    let id = create(&app, &token, "c3", "c2").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![pdf_by_sha("invoice", &pdf_again)]).await), vec![true]);
    assert_eq!(finalize(&app, &token, &id).await["state"], "processing");
    let again_id = render_next(&app, &page, &drawn).await;
    assert_eq!(Render::find_or_fail(again_id).await?.source_fingerprint, sha_again);
    assert_eq!(Blob::find(sha_again.clone()).await?.and_then(|b| b.pdf_fingerprint), Some(drawn.clone()));
    let third = snapshot(3, "invoice").await?;
    assert_eq!((third.state.as_str(), third.source_fingerprint.as_str()), ("unchanged", drawn.as_str()));
    assert!(Blob::find(sha.clone()).await?.is_some(), "the first file is kept");

    // #4: the new bytes again: matched by their hash, with no upload and no render.
    let id = create(&app, &token, "c4", "c3").await;
    assert_eq!(upload_urls(&register(&app, &token, &id, vec![pdf_by_sha("invoice", &pdf_again)]).await), vec![false]);
    assert_eq!(finalize(&app, &token, &id).await["conclusion"], "unchanged");
    assert_eq!(Render::query().count().await?, 2, "no third render");
    Ok(())
}

#[laravel::test]
async fn a_renderer_that_reports_no_fingerprint_leaves_the_files_hash(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let pdf = b"%PDF-1.4 from an older renderer".to_vec();
    let sha = visualci_core::sha256_hex(&pdf);
    let id = create(&app, &token, "c1", "c0").await;
    register(&app, &token, &id, vec![pdf_by_sha("invoice", &pdf)]).await;
    finalize(&app, &token, &id).await;
    // An older renderer: its completion has no document_fingerprint.
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    let job = claimed.json()["job"].clone();
    let (render_id, claim) = (job["id"].as_i64().unwrap(), job["token"].as_str().unwrap().to_string());
    let page = png([1, 1, 1]);
    let page_sha = visualci_core::sha256_hex(&page);
    let uploads = app
        .post(format!("/internal/renderer/renders/{render_id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "files": [{ "sha256": page_sha, "size": page.len(), "content_type": "image/png" }] }))
        .await;
    if let Some(url) = uploads.json()["upload_urls"][&page_sha].as_str() {
        put(url, page.clone(), "image/png").await;
    }
    app.post(format!("/internal/renderer/renders/{render_id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "pages": [{ "image": page_sha, "image_fingerprint": pixel_fingerprint(&page),
            "fingerprint": "e".repeat(64), "width": 16, "height": 16, "text": "" }] }))
        .await
        .assert_ok();
    let s = snapshot(1, "invoice").await?;
    assert_eq!((s.state.as_str(), s.source_fingerprint.as_str()), ("added", sha.as_str()));
    assert_eq!(Blob::find(sha).await?.and_then(|b| b.pdf_fingerprint), None);
    Ok(())
}

#[laravel::test]
async fn groups_can_name_images_by_their_files_hash(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let shot = png([9, 9, 9]);
    let id = create(&app, &token, "c1", "c0").await;
    register(&app, &token, &id, vec![image_by_sha("suite/home/hero/desktop", &shot)]).await;
    finalize(&app, &token, &id).await;

    // The client hashes the image's entry by its file's SHA-256 and says so.
    let entry = visualci_core::manifest::Entry {
        name: "suite/home/hero/desktop".into(),
        platform: String::new(),
        kind: "image".into(),
        fingerprint: visualci_core::sha256_hex(&shot),
        format: None,
        engine: None,
        threshold: None,
        ignore_anti_aliasing: None,
        ignore: json!({ "json_paths": [], "text_patterns": [] }),
    };
    let groups: Vec<Value> = visualci_core::manifest::groups(std::slice::from_ref(&entry), Default::default())
        .into_iter()
        .map(|g| json!({ "key": g.key, "hash": g.hash, "count": g.count }))
        .collect();
    let id = create(&app, &token, "c2", "c1").await;
    let checked = app
        .post(format!("/api/v1/builds/{id}/groups"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "groups": groups, "image_hash": "sha256" }))
        .await;
    checked.assert_ok();
    assert_eq!(checked.json()["unchanged"], json!(["suite/home"]), "{}", checked.json());

    // Hashed the published CLIs' way (by pixel fingerprint) without saying so, the same entry doesn't match.
    let id = create(&app, &token, "c3", "c1").await;
    let mismatched = app
        .post(format!("/api/v1/builds/{id}/groups"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "groups": groups }))
        .await;
    assert_eq!(mismatched.json()["changed"], json!(["suite/home"]), "{}", mismatched.json());
    let refused = app
        .post(format!("/api/v1/builds/{id}/groups"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "groups": [], "image_hash": "md5" }))
        .await;
    refused.assert_status(400);
    Ok(())
}

// Incident, 4 Dec 2026: a new project's first build (3,634 images sent by hash) downloaded and decoded its files one at
// a time on the async runtime's thread, and held the only worker for minutes.

/// A 64x64 PNG of colour `i`, so each of many images is its own file with its own fingerprint.
fn numbered_png(i: usize) -> Vec<u8> {
    let rgb = [u8::try_from(i % 256).unwrap(), u8::try_from(i / 256).unwrap(), 77];
    let image = image::RgbaImage::from_fn(64, 64, |x, y| {
        if (x + y) % 9 == 0 { image::Rgba([0, 0, 0, 255]) } else { image::Rgba([rgb[0], rgb[1], rgb[2], 255]) }
    });
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

#[laravel::test]
async fn three_hundred_new_images_are_fingerprinted_while_requests_still_answer(
    app: Application,
) -> laravel::Result<()> {
    use futures_util::stream::{self, StreamExt};
    let started = std::time::Instant::now();
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let files: Vec<Vec<u8>> = (0..300).map(numbered_png).collect();
    let id = create(&app, &token, "c1", "c0").await;
    let params: Vec<Value> =
        files.iter().enumerate().map(|(i, b)| image_by_sha(&format!("shot-{i:03}"), b).0).collect();
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "snapshots": params }))
        .await;
    registered.assert_ok();
    let answer = registered.json().clone();
    let uploads: Vec<(String, Vec<u8>)> = answer["snapshots"]
        .as_array()
        .unwrap()
        .iter()
        .zip(&files)
        .map(|(a, b)| (a["upload_url"].as_str().expect("a new file").to_string(), b.clone()))
        .collect();
    stream::iter(uploads)
        .for_each_concurrent(16, |(url, bytes)| async move { put(&url, bytes, "image/png").await })
        .await;

    // Processing runs inline (the sync queue) in this task; a request made alongside it still answers quickly, as
    // nothing heavy runs on the runtime's thread.
    let finished = AtomicBool::new(false);
    let processing = async {
        let done = finalize(&app, &token, &id).await;
        finished.store(true, Ordering::SeqCst);
        done
    };
    let probing = async {
        let mut slowest = std::time::Duration::ZERO;
        let mut probes = 0;
        while !finished.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            let asked = std::time::Instant::now();
            app.get("/up").await.assert_ok();
            slowest = slowest.max(asked.elapsed());
            probes += 1;
        }
        (slowest, probes)
    };
    let (done, (slowest, probes)) = tokio::join!(processing, probing);
    assert_eq!(done["state"], "completed", "{done}");
    assert!(probes > 0, "no request was made while the build processed");
    assert!(slowest < std::time::Duration::from_secs(1), "a request took {slowest:?} while the build processed");

    let shas: Vec<String> = files.iter().map(|b| visualci_core::sha256_hex(b)).collect();
    let blobs = Blob::query().filter(Blob::sha256.is_in(shas.clone())).get().await?;
    assert_eq!(blobs.len(), 300);
    for blob in &blobs {
        let bytes = &files[shas.iter().position(|s| *s == blob.sha256).unwrap()];
        assert_eq!(blob.pixel_fingerprint, Some(pixel_fingerprint(bytes)), "{}", blob.sha256);
        assert_eq!((blob.width, blob.height), (Some(64), Some(64)), "{}", blob.sha256);
    }
    let added: Option<i64> =
        db::query!("SELECT COUNT(*) FROM snapshots s JOIN builds b ON b.id = s.build_id WHERE b.pid::text = {id} AND s.state = 'added' AND s.source_fingerprint <> ''")
            .scalar()
            .await?;
    assert_eq!(added, Some(300));
    assert!(started.elapsed() < std::time::Duration::from_secs(30), "took {:?}", started.elapsed());
    Ok(())
}

#[tokio::test]
async fn fingerprinting_downloads_no_more_files_at_once_than_its_concurrency() {
    let in_flight = AtomicUsize::new(0);
    let most = AtomicUsize::new(0);
    let shas: Vec<String> = (0..40).map(|i| format!("{i:064x}")).collect();
    let started = std::time::Instant::now();
    let files = shas.iter().map(|sha| (sha.clone(), 1024)).collect();
    let infos = app::domain::blobs::fingerprint_files(files, 8, 1 << 30, |sha| {
        let (in_flight, most) = (&in_flight, &most);
        async move {
            let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            in_flight.fetch_sub(1, Ordering::SeqCst);
            let i = usize::from_str_radix(&sha, 16).unwrap();
            Ok(numbered_png(i))
        }
    })
    .await;
    assert_eq!(most.load(Ordering::SeqCst), 8, "downloads at once");
    // 40 slow downloads, 8 at a time: five rounds, not forty.
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "took {:?}", started.elapsed());
    assert_eq!(infos.len(), 40);
    for (i, sha) in shas.iter().enumerate() {
        let (fp, w, h) = infos[sha].clone().expect("an image").info;
        assert_eq!((fp, w, h), (pixel_fingerprint(&numbered_png(i)), 64, 64));
    }
}

#[tokio::test]
async fn fingerprinting_holds_no_more_bytes_of_files_at_once_than_its_budget() {
    // 12 files of 30 MiB, a 64 MiB budget: two at a time, though eight could go by count; and one of 100 MiB, larger
    // than the budget, alone.
    let (in_flight, most, most_bytes, bytes) =
        (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let mib = 1024 * 1024;
    let mut files: Vec<(String, u64)> = (0..12).map(|i| (format!("{i:064x}"), 30 * mib)).collect();
    files.insert(5, (format!("{:064x}", 99), 100 * mib));
    let sizes: HashMap<String, u64> = files.iter().cloned().collect();
    let infos = app::domain::blobs::fingerprint_files(files, 8, 64 * mib, |sha| {
        let (in_flight, most, most_bytes, bytes, size) = (&in_flight, &most, &most_bytes, &bytes, sizes[&sha] as usize);
        async move {
            most.fetch_max(in_flight.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            most_bytes.fetch_max(bytes.fetch_add(size, Ordering::SeqCst) + size, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            in_flight.fetch_sub(1, Ordering::SeqCst);
            bytes.fetch_sub(size, Ordering::SeqCst);
            Ok(numbered_png(usize::from_str_radix(&sha, 16).unwrap()))
        }
    })
    .await;
    assert_eq!(infos.len(), 13);
    assert!(infos.values().all(Result::is_ok));
    assert_eq!(most.load(Ordering::SeqCst), 2, "downloads at once");
    assert_eq!(most_bytes.load(Ordering::SeqCst) as u64, 100 * mib, "the 100 MiB file alone, and never more");
}

#[tokio::test]
async fn fingerprinting_decodes_off_the_runtime_thread() {
    // A large image takes a while to decode and fingerprint; this runtime has one thread, so a ticker on it stalls for
    // that long if the decoding runs there.
    let big = {
        let image =
            image::RgbaImage::from_fn(3000, 3000, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 9, 255]));
        let mut bytes = Vec::new();
        image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
        bytes
    };
    let one = std::time::Instant::now();
    pixel_fingerprint(&big);
    let decoding = one.elapsed();
    assert!(decoding > std::time::Duration::from_millis(40), "decoding took only {decoding:?}: use a larger image");

    let finished = AtomicBool::new(false);
    let shas: Vec<String> = (0..4).map(|i| format!("{i:064x}")).collect();
    let fingerprinting = async {
        let files = shas.into_iter().map(|sha| (sha, 1024)).collect();
        let infos = app::domain::blobs::fingerprint_files(files, 1, 1 << 30, |_| {
            let bytes = big.clone();
            async move { Ok(bytes) }
        })
        .await;
        finished.store(true, Ordering::SeqCst);
        infos
    };
    let ticking = async {
        let mut longest = std::time::Duration::ZERO;
        let mut last = std::time::Instant::now();
        while !finished.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            longest = longest.max(last.elapsed());
            last = std::time::Instant::now();
        }
        longest
    };
    let (infos, longest) = tokio::join!(fingerprinting, ticking);
    assert!(infos.values().all(Result::is_ok));
    assert!(longest < decoding / 2, "the runtime stalled for {longest:?}; one decode takes {decoding:?}");
}

#[laravel::test]
async fn a_finished_render_wakes_only_the_processing_builds_that_wait_on_it(_app: Application) -> laravel::Result<()> {
    use app::jobs::process_build::ProcessBuild;
    use laravel::model::create;
    let project = fixtures::project(&fixtures::organization("wake").await?, "docs").await?;
    for blob in ["blob-invoice", "blob-other", "blob-receipt-2", "blob-home"] {
        app::domain::blobs::register(blob, 1, "application/pdf").await?;
    }
    let render =
        app::domain::renders::find_or_queue(project.id, "fp-invoice", "pdfium/150/1", "blob-invoice", None).await?;
    let other = app::domain::renders::find_or_queue(project.id, "fp-other", "pdfium/150/1", "blob-other", None).await?;
    let mut number = 0;
    let mut build = async |state: &str| -> laravel::Result<Build> {
        number += 1;
        create!(Build {
            pid: laravel::str::uuid7(),
            project_id: project.id,
            number: number,
            commit_sha: format!("c{number}"),
            branch: "main",
            state: state,
        })
        .await
    };
    let snapshot = async |build: &Build, name: &str, kind: &str, blob: &str, render_id: Option<i64>| {
        create!(Snapshot {
            pid: laravel::str::uuid7(),
            build_id: build.id,
            group_key: "g",
            name: name,
            kind: kind,
            source_fingerprint: format!("fp-{blob}"),
            source_blob: Some(blob.to_string()),
            render_id: render_id,
            state: "pending",
        })
        .await
    };
    // Drawn by the render
    let uses = build("processing").await?;
    snapshot(&uses, "invoice.pdf", "document", "blob-invoice", Some(render.id)).await?;
    // Waiting for its base's PDF (the render's file, in an earlier build) to be drawn with its own settings
    let earlier = build("completed").await?;
    snapshot(&earlier, "receipt.pdf", "document", "blob-invoice", Some(other.id)).await?;
    let redraws = build("processing").await?;
    snapshot(&redraws, "receipt.pdf", "document", "blob-receipt-2", Some(other.id)).await?;
    // Neither: another document, an image, and a finished build that used the render
    let unrelated = build("processing").await?;
    snapshot(&unrelated, "other.pdf", "document", "blob-other", Some(other.id)).await?;
    snapshot(&unrelated, "home.png", "image", "blob-home", None).await?;
    let done = build("completed").await?;
    snapshot(&done, "invoice.pdf", "document", "blob-invoice", Some(render.id)).await?;

    let jobs = laravel::queue::fake();
    app::domain::renders::wake_waiting(&render).await?;
    let mut woken: Vec<i64> = jobs.pushed::<ProcessBuild>().iter().map(|j| j.job().build_id).collect();
    woken.sort_unstable();
    assert_eq!(woken, vec![uses.id, redraws.id]);
    Ok(())
}

/// A blob's preview, its ThumbHash decoded to the average colour it draws.
async fn preview_of(bytes: &[u8]) -> laravel::Result<(Option<String>, Option<[u8; 3]>)> {
    use base64::Engine as _;
    let blob = Blob::find(visualci_core::sha256_hex(bytes)).await?.expect("the blob");
    let drawn = blob.thumbhash.as_deref().filter(|h| !h.is_empty()).map(|h| {
        let hash = base64::engine::general_purpose::STANDARD.decode(h).expect("base64");
        let (r, g, b, _) = thumbhash::thumb_hash_to_average_rgba(&hash).expect("a ThumbHash");
        [r, g, b].map(|c| (c * 255.0).round() as u8)
    });
    Ok((blob.color, drawn))
}

/// Forget the previews a build's processing gave its files, and where the previews job has got to, as before
/// previews existed.
async fn forget_previews() -> laravel::Result<()> {
    db::query!("UPDATE blobs SET color = NULL, thumbhash = NULL").update().await?;
    for key in [app::domain::blob_previews::BELOW, app::domain::blob_previews::ABOVE] {
        laravel::cache::forget(key).await?;
    }
    Ok(())
}

#[laravel::test]
async fn processing_gives_a_new_image_its_average_colour_and_thumbhash(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let id = create(&app, &token, "c1", "c0").await;
    register(&app, &token, &id, vec![image_by_sha("home", &png([30, 31, 34]))]).await;
    assert_eq!(finalize(&app, &token, &id).await["state"], "completed");
    let (color, drawn) = preview_of(&png([30, 31, 34])).await?;
    assert_eq!(color.as_deref(), Some("#1e1f22"));
    let drawn = drawn.expect("a ThumbHash");
    assert!(drawn.iter().zip([30, 31, 34]).all(|(&d, w)| d.abs_diff(w) <= 3), "the ThumbHash draws {drawn:?}");

    // The build page gives its thumbnail that colour, to show until the image loads.
    use app::models::{Organization, Project, User};
    let build = Build::query().filter(Build::pid.eq(id.parse::<laravel::str::Uuid>().unwrap())).first().await?.unwrap();
    let project = Project::query().filter(Project::id.eq(build.project_id)).first().await?.unwrap();
    let o = Organization::query().filter(Organization::id.eq(project.organization_id)).first().await?.unwrap();
    let ada = laravel::model::create!(User {
        pid: laravel::str::uuid7(),
        name: "Ada",
        email: "ada@example.com",
        staff: false
    })
    .await?;
    fixtures::member(&o, &ada, "admin").await?;
    let (org, project, number) = (&o.slug, &project.slug, build.number);
    let page = app.get(format!("/api/ui/orgs/{org}/projects/{project}/builds/{number}")).acting_as(&ada).await;
    page.assert_ok();
    assert_eq!(page.json()["snapshots"][0]["thumbnail_color"], "#1e1f22", "{}", page.json());
    Ok(())
}

#[laravel::test]
async fn the_previews_job_fills_in_older_images_and_marks_a_file_it_cant_read(app: Application) -> laravel::Result<()> {
    use app::domain::blob_previews::{BUDGET, run};
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let (red, broken) = (png([255, 0, 0]), b"\x89PNG\r\n\x1a\nnot really".to_vec());
    let id = create(&app, &token, "c1", "c0").await;
    register(&app, &token, &id, vec![image_by_sha("red", &red), image_by_sha("broken", &broken)]).await;
    finalize(&app, &token, &id).await;
    forget_previews().await?;

    let first = run(&store, BUDGET).await?;
    assert_eq!((first.filled, first.unreadable, first.backfilled, first.behind), (1, 1, true, false));
    assert_eq!(preview_of(&red).await?.0.as_deref(), Some("#ff0000"));
    assert_eq!(preview_of(&broken).await?, (Some(String::new()), None), "marked as unreadable");
    // Nothing left: the unreadable file isn't tried again.
    let again = run(&store, BUDGET).await?;
    assert_eq!((again.filled, again.unreadable), (0, 0));
    Ok(())
}

#[laravel::test]
async fn the_previews_job_is_behind_when_an_hour_old_image_is_past_where_it_got_to(
    app: Application,
) -> laravel::Result<()> {
    use app::domain::blob_previews::run;
    let store = fixtures::blob_store().await?;
    let token = project_token().await?;
    let id = create(&app, &token, "c1", "c0").await;
    register(&app, &token, &id, vec![image_by_sha("home", &png([1, 1, 1]))]).await;
    finalize(&app, &token, &id).await;
    // The walk up got as far as the snapshot before this one, which was stored two hours ago.
    let newest = db::query!("SELECT max(id) FROM snapshots").scalar::<i64>().await?.expect("a snapshot");
    db::query!("UPDATE snapshots SET created_at = now() - interval '2 hours' WHERE id = {newest}").update().await?;
    let before = newest - 1;
    for key in [app::domain::blob_previews::BELOW, app::domain::blob_previews::ABOVE] {
        laravel::cache::put(key, before, laravel::time::ToSpan::minutes(5)).await?;
    }
    assert!(run(&store, std::time::Duration::ZERO).await?.behind, "no time to catch up");
    let caught_up = run(&store, app::domain::blob_previews::BUDGET).await?;
    assert!(!caught_up.behind);
    Ok(())
}

#[laravel::test]
async fn a_removed_snapshot_shows_its_base_and_a_documents_thumbnail_gets_a_colour(
    app: Application,
) -> laravel::Result<()> {
    use app::domain::blob_previews::{BUDGET, run};
    let store = fixtures::blob_store().await?;
    Box::pin(app::domain::demo::screenshots_seed(&store, "1")).await?;
    // A document's page images are only ever decoded by the previews job.
    let first = run(&store, BUDGET).await?;
    assert!(first.backfilled && first.filled > 0, "{first:?}");
    let ada = app::models::User::query().filter(app::models::User::email.eq("ada@example.com")).first().await?;
    let page = app.get("/api/ui/orgs/acme/projects/web/builds/3").acting_as(&ada.expect("Ada")).await;
    page.assert_ok();
    let rows = page.json()["snapshots"].as_array().expect("rows").clone();
    let row = |name: &str| rows.iter().find(|r| r["name"] == name).cloned().unwrap_or_else(|| panic!("no {name}"));
    let colour = |r: &Value| r["thumbnail_color"].as_str().is_some_and(|c| c.len() == 7 && c.starts_with('#'));
    // The removed one's tile is its base's image, and its colour.
    let removed = row("signup/1440-light");
    assert_eq!(removed["state"], "removed");
    assert!(removed["thumbnail_url"].is_string() && colour(&removed), "{removed}");
    let receipt = row("receipt.pdf");
    assert!(receipt["thumbnail_url"].is_string() && colour(&receipt), "{receipt}");
    Ok(())
}
