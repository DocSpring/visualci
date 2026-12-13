//! A page of a document passes as "approved before" only when the same page, in the same place, was approved
//! (sc-10497): a PDF whose two pages swap places, or whose second page becomes a copy of its first, is a change to
//! review, though every page's image is one an approved version of the document holds somewhere. And a page whose PDF
//! changed but draws the same pixels is unchanged, with its text diff (DocSpring/visualci#474).

use app::models::{Build, SnapshotPage};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const RENDERER: &str = "Bearer renderer-test-token";

pub(super) async fn project_token() -> laravel::Result<String> {
    let org = fixtures::organization(&format!("pages-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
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

pub(super) fn png(rgb: [u8; 3]) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(16, 16, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

pub(super) async fn put(url: &str, bytes: Vec<u8>, content_type: &str) {
    let r = app::testing::fixtures::upload(url, content_type, bytes).await;
    assert!(r.status().is_success(), "uploading: {}", r.status());
}

/// Send a build on `main` of one PDF, `pdf`, and finalize it: it waits for its render. `pdf_text_masks` sends with it
/// too.
pub(super) async fn send(app: &Application, token: &str, commit: &str, parent: &str, pdf: &[u8]) {
    send_with(app, token, json!({ "commit": commit, "branch": "main", "parent_commits": [parent] }), pdf).await;
}

/// [`send`], with the build's own fields (its visualci.yml as `config`, say).
pub(super) async fn send_with(app: &Application, token: &str, build: Value, pdf: &[u8]) {
    let auth = format!("Bearer {token}");
    let created = app.post("/api/v1/builds").header("authorization", &auth).json(build).await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_string();
    let snapshot = json!({
        "name": "invoice", "kind": "document", "sha256": visualci_core::sha256_hex(pdf), "size": pdf.len(),
        "content_type": "application/pdf"
    });
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [snapshot] }))
        .await;
    registered.assert_ok();
    if let Some(url) = registered.json()["snapshots"][0]["upload_url"].as_str() {
        put(url, pdf.to_vec(), "application/pdf").await;
    }
    app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await.assert_ok();
}

/// Claim the next render and complete it with these pages: each its PNG and the PDF fingerprint of what it draws.
pub(super) async fn render_next(app: &Application, pages: &[(&[u8], &str)]) {
    let pages: Vec<(&[u8], &str, &str)> = pages.iter().map(|&(png, fingerprint)| (png, fingerprint, "")).collect();
    render_with_text(app, &pages).await;
}

/// [`render_next`], with each page's text.
async fn render_with_text(app: &Application, pages: &[(&[u8], &str, &str)]) {
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    claimed.assert_ok();
    let job = claimed.json()["job"].clone();
    let (id, claim) = (job["id"].as_i64().expect("a render to claim"), job["token"].as_str().unwrap().to_string());
    let files: Vec<Value> = pages
        .iter()
        .map(|(png, _, _)| json!({ "sha256": visualci_core::sha256_hex(png), "size": png.len(), "content_type": "image/png" }))
        .collect();
    let uploads = app
        .post(format!("/internal/renderer/renders/{id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "files": files }))
        .await;
    uploads.assert_ok();
    let urls = uploads.json()["upload_urls"].clone();
    let mut done_pages = Vec::new();
    for (png, fingerprint, text) in pages {
        let sha = visualci_core::sha256_hex(png);
        if let Some(url) = urls[&sha].as_str() {
            put(url, png.to_vec(), "image/png").await;
        }
        let pixels = visualci_core::image_hash::fingerprint_bytes(png).expect("an image");
        done_pages.push(json!({
            "image": sha, "image_fingerprint": pixels, "fingerprint": fingerprint, "width": 16, "height": 16, "text": text
        }));
    }
    let done = app
        .post(format!("/internal/renderer/renders/{id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "pages": done_pages, "document_fingerprint": format!("{id:0>64}") }))
        .await;
    done.assert_ok();
    if done.json()["state"] != "done" {
        let render = app::models::Render::find(id).await.ok().flatten();
        panic!("render {id} {}: {:?}", done.json(), render.and_then(|r| r.error));
    }
}

/// The build's snapshot's state, and its pages' states in order.
pub(super) async fn result(number: i32) -> laravel::Result<(String, Vec<String>)> {
    let build = Build::query().filter(Build::number.eq(number)).first().await?.expect("the build");
    let snapshot = app::domain::snapshots::named_in_build(build.id, "invoice").await?.into_iter().next().expect("it");
    let pages = SnapshotPage::query()
        .filter(SnapshotPage::snapshot_id.eq(snapshot.id))
        .order_by(SnapshotPage::position.asc())
        .get()
        .await?;
    Ok((snapshot.state, pages.into_iter().map(|p| p.state).collect()))
}

#[laravel::test]
async fn a_documents_pages_swapped_or_copied_are_changes_not_approved_variants(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(swapped(app)).await
}

async fn swapped(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let (p, q) = (png([200, 30, 30]), png([30, 30, 200]));
    let fp = |c: char| c.to_string().repeat(64);

    // #1, the default branch's first build: page 1 is P and page 2 is Q, approved as the baseline.
    send(&app, &token, "c1", "c0", b"%PDF-1.4 invoice: P then Q").await;
    render_next(&app, &[(&p, &fp('a')), (&q, &fp('b'))]).await;
    assert_eq!(result(1).await?.0, "added");

    // #2 swaps them. What each page draws differs from #1's (so they're compared as changed pages, in place), while
    // each image is one #1 approved: at the other page.
    send(&app, &token, "c2", "c1", b"%PDF-1.4 invoice: Q then P").await;
    render_next(&app, &[(&q, &fp('c')), (&p, &fp('d'))]).await;
    let (state, pages) = result(2).await?;
    assert_eq!(pages, ["changed", "changed"], "neither page is where #1 approved it");
    assert_eq!(state, "changed", "the swap is for review");

    // #3 makes page 2 a copy of page 1, against #1 (#2 is unreviewed, so #1 is still the baseline).
    send(&app, &token, "c3", "c1", b"%PDF-1.4 invoice: P then P").await;
    render_next(&app, &[(&p, &fp('e')), (&p, &fp('f'))]).await;
    let (state, pages) = result(3).await?;
    assert_eq!(pages, ["unchanged", "changed"], "page 2's image was approved only as page 1");
    assert_eq!(state, "changed");

    // #4 keeps P then Q, drawn differently (#2 and #3 are unreviewed: the baseline is still #1's). Each image is the
    // one #1 approved at that page, so both still pass as approved before.
    send(&app, &token, "c4", "c1", b"%PDF-1.4 invoice: P then Q again").await;
    render_next(&app, &[(&p, &fp('0')), (&q, &fp('9'))]).await;
    let (state, pages) = result(4).await?;
    assert!(pages.iter().all(|s| s == "unchanged" || s == "variant"), "{pages:?}");
    assert_eq!(state, "unchanged");
    Ok(())
}

#[laravel::test]
async fn a_page_that_draws_the_same_pixels_with_other_text_waits_for_review(app: Application) -> laravel::Result<()> {
    Box::pin(text_only(app)).await
}

/// Two scans of a page with different OCR text (an invisible text layer): their PDFs' fingerprints differ, their pixels
/// don't. The text is a change to review (Nathan, 8 Dec 2026: like a pixel change), shown by its text diff. A third
/// scan with the baseline's text, another PDF again, is unchanged.
async fn text_only(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    // A colour no other test draws: tests share the blob bucket, and an image another test also renders is proved by
    // a proof object keyed by render id and image, which every test's database numbers from 1. The other test's render
    // deleted that proof before this one's was checked, failing it ("wasn't uploaded for this render").
    let p = png([60, 150, 90]);
    send(&app, &token, "c1", "c0", b"%PDF-1.4 scan, OCR one").await;
    render_with_text(&app, &[(&p, &"a".repeat(64), "Visible\nOCR text one")]).await;
    send(&app, &token, "c2", "c1", b"%PDF-1.4 scan, OCR two").await;
    render_with_text(&app, &[(&p, &"b".repeat(64), "Visible\nOCR text two")]).await;
    let (state, pages) = result(2).await?;
    assert_eq!((state.as_str(), pages.as_slice()), ("changed", ["changed".to_string()].as_slice()));

    let build = Build::query().filter(Build::number.eq(2)).first().await?.expect("the build");
    assert_eq!(build.review_state, "pending", "it waits for review");
    let snapshot = app::domain::snapshots::named_in_build(build.id, "invoice").await?.into_iter().next().expect("it");
    let store = app::storage::BlobStore::current().await?;
    let detail = app::domain::detail::review_detail(&snapshot, &store, 3).await?;
    let page = &detail.pages[0];
    assert_eq!((page.op.as_str(), page.state.as_str(), page.diff.is_none()), ("changed", "changed", true));
    let lines: Vec<String> = page.text_diff.iter().map(|l| format!("{}{}", l.tag, l.text)).collect();
    assert!(lines.contains(&"-OCR text one".to_string()) && lines.contains(&"+OCR text two".to_string()), "{lines:?}");

    // The baseline's text in another PDF (its fingerprint differs again; #2 isn't approved, so #1 is the baseline):
    // the same pixels and text, nothing to review
    send(&app, &token, "c3", "c2", b"%PDF-1.4 scan, OCR one again").await;
    render_with_text(&app, &[(&p, &"c".repeat(64), "Visible\nOCR text one")]).await;
    let (state, _) = result(3).await?;
    assert_eq!(state, "unchanged");
    let build = Build::query().filter(Build::number.eq(3)).first().await?.expect("the build");
    let snapshot = app::domain::snapshots::named_in_build(build.id, "invoice").await?.into_iter().next().expect("it");
    let detail = app::domain::detail::review_detail(&snapshot, &store, 3).await?;
    assert_eq!((detail.pages[0].op.as_str(), detail.pages[0].state.as_str()), ("unchanged", "unchanged"));
    Ok(())
}

#[laravel::test]
async fn a_page_another_pdf_draws_the_same_is_unchanged_beside_a_changed_page(app: Application) -> laravel::Result<()> {
    Box::pin(one_page_changed(app)).await
}

/// A two-page document written again with an edit on page 1 only (LibreOffice writes a new PDF every time, so neither
/// page's fingerprint matches): page 1 is changed, and page 2, which draws the same pixels and text, is unchanged in
/// its op as well as its state. An agent reading `op` was told page 2 changed (sc-12360's production check, build
/// 5454).
async fn one_page_changed(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    // Colours no other test draws (see `text_only`)
    let (before, after, same) = (png([71, 140, 201]), png([71, 140, 202]), png([180, 95, 33]));
    send(&app, &token, "c1", "c0", b"%PDF-1.4 report, revenue grew 12%").await;
    render_with_text(&app, &[(&before, &"1".repeat(64), "Revenue grew 12%"), (&same, &"2".repeat(64), "Totals")]).await;
    send(&app, &token, "c2", "c1", b"%PDF-1.4 report, revenue grew 14%").await;
    render_with_text(&app, &[(&after, &"3".repeat(64), "Revenue grew 14%"), (&same, &"4".repeat(64), "Totals")]).await;
    let (state, pages) = result(2).await?;
    assert_eq!(
        (state.as_str(), pages.as_slice()),
        ("changed", ["changed".to_string(), "unchanged".to_string()].as_slice())
    );

    let build = Build::query().filter(Build::number.eq(2)).first().await?.expect("the build");
    let snapshot = app::domain::snapshots::named_in_build(build.id, "invoice").await?.into_iter().next().expect("it");
    let store = app::storage::BlobStore::current().await?;
    let detail = app::domain::detail::review_detail(&snapshot, &store, 3).await?;
    let ops: Vec<(&str, &str)> = detail.pages.iter().map(|p| (p.op.as_str(), p.state.as_str())).collect();
    assert_eq!(ops, [("changed", "changed"), ("unchanged", "unchanged")]);
    Ok(())
}
