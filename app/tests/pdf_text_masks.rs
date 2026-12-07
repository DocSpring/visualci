//! `pdf_text_patterns` (sc-10701): where text matching a pattern is drawn on a PDF page, base and head alike, the
//! pixels aren't compared and the text drops out of the page's text. A render reads the pages' layouts only for
//! snapshots such a rule applies to (its key has `+text`), and only a renderer that reads layouts claims it.

use app::models::{Build, SnapshotPage};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const RENDERER: &str = "Bearer renderer-test-token";
const DATE: &str = r"\d{2}:\d{2}";
const ADDRESS: &str = "0x[0-9a-f]+";

async fn project_token() -> laravel::Result<String> {
    let org = fixtures::organization("pdf-text-masks").await?;
    let project = fixtures::project(&org, "docs").await?;
    let rules = json!([{ "snapshots": "invoice", "pdf_text_patterns": [DATE, ADDRESS] }]);
    let id = project.id;
    db::query!("UPDATE projects SET ignore_rules = {rules} WHERE id = {id}").update().await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let hash = app::models::token_hash(&token);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok(token)
}

/// A 64×40 white page with black (or `shade`) blocks, each `(x, y, width, height)`.
fn page(blocks: &[(u32, u32, u32, u32, u8)]) -> Vec<u8> {
    let mut image = image::RgbaImage::from_pixel(64, 40, image::Rgba([255, 255, 255, 255]));
    for &(x, y, w, h, shade) in blocks {
        for (px, py) in (x..x + w).flat_map(|px| (y..y + h).map(move |py| (px, py))) {
            image.put_pixel(px, py, image::Rgba([shade, shade, shade, 255]));
        }
    }
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

/// A line of text at `(x, top)`, `step` pixels a character, 9 high.
fn line(text: &str, x: u32, top: u32, step: u32) -> Value {
    let n = u32::try_from(text.chars().count()).expect("short");
    json!({ "b": [x, top, x + n * step, top + 9], "t": text, "x": (0..=n).map(|i| x + i * step).collect::<Vec<_>>() })
}

async fn put(url: &str, bytes: Vec<u8>, content_type: &str) {
    let r = reqwest::Client::new().put(url).header("content-type", content_type).body(bytes).send().await.unwrap();
    assert!(r.status().is_success(), "uploading: {}", r.status());
}

/// Send a build on `main` of one PDF and finalize it: it waits for its render.
async fn send(app: &Application, token: &str, commit: &str, parent: &str, pdf: &[u8]) {
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": commit, "branch": "main", "parent_commits": [parent] }))
        .await;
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

/// Claim the next render as a renderer that reads layouts, and complete it with one page: its PNG, the PDF
/// fingerprint of what it draws, its text and its layout's lines.
async fn render_next(app: &Application, png: &[u8], fingerprint: &str, text: &str, lines: Value) {
    // A renderer that doesn't read layouts never gets a render that needs them.
    let older = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1" }))
        .await;
    older.assert_ok();
    assert_eq!(older.json()["job"], Value::Null);
    let claimed = app
        .post("/internal/renderer/claim")
        .header("authorization", RENDERER)
        .json(json!({ "renderer_version": "1", "text_layout": true }))
        .await;
    claimed.assert_ok();
    let job = claimed.json()["job"].clone();
    assert_eq!(job["text_layout"], true);
    let (id, claim) = (job["id"].as_i64().expect("a render to claim"), job["token"].as_str().unwrap().to_string());
    let sha = visualci_core::sha256_hex(png);
    let uploads = app
        .post(format!("/internal/renderer/renders/{id}/uploads"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "files": [{ "sha256": sha, "size": png.len(), "content_type": "image/png" }] }))
        .await;
    uploads.assert_ok();
    if let Some(url) = uploads.json()["upload_urls"][&sha].as_str() {
        put(url, png.to_vec(), "image/png").await;
    }
    let pixels = visualci_core::image_hash::fingerprint_bytes(png).expect("an image");
    let layout = json!({ "lines": lines }).to_string();
    let done_page = json!({
        "image": sha, "image_fingerprint": pixels, "fingerprint": fingerprint, "width": 64, "height": 40,
        "text": text, "layout": layout
    });
    let done = app
        .post(format!("/internal/renderer/renders/{id}/complete"))
        .header("authorization", RENDERER)
        .header("x-render-token", &claim)
        .json(json!({ "pages": [done_page], "document_fingerprint": format!("{id:0>64}") }))
        .await;
    done.assert_ok();
    assert_eq!(done.json()["state"], "done");
}

/// The build's snapshot's state, and its page row (when stored).
async fn result(number: i32) -> laravel::Result<(String, Option<SnapshotPage>)> {
    let build = Build::query().filter(Build::number.eq(number)).first().await?.expect("the build");
    let snapshot = app::domain::snapshots::named_in_build(build.id, "invoice").await?.into_iter().next().expect("it");
    let page = SnapshotPage::query().filter(SnapshotPage::snapshot_id.eq(snapshot.id)).first().await?;
    Ok((snapshot.state, page))
}

/// The labels of a page's diff's masked areas.
async fn masked_labels(page: &SnapshotPage) -> laravel::Result<Vec<String>> {
    let diff = app::models::Diff::find_or_fail(page.diff_id.expect("a diff")).await?;
    let result: visualci_core::diff::DiffResult = serde_json::from_value(diff.result.clone()).expect("a diff result");
    Ok(result.masked_labels)
}

#[laravel::test]
async fn matched_text_on_a_pdf_page_is_masked_where_it_was_and_where_it_is(app: Application) -> laravel::Result<()> {
    Box::pin(masked(app)).await
}

async fn masked(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let token = project_token().await?;
    let fp = |c: char| c.to_string().repeat(64);
    // "Printed 12:34" on top, 2 px a character from x 4: the time's characters 8 to 13 are x 20 to 30. "at 0x7f00"
    // below, 3 px a character from x 4: the address, characters 3 to 9, is x 13 to 31. The blocks stand for the glyphs.
    let date = |top| line("Printed 12:34", 4, top, 2);
    let address = |top| line("at 0x7f00", 4, top, 3);

    // #1, the default branch's first build: the baseline.
    send(&app, &token, "c1", "c0", b"%PDF-1.4 invoice one").await;
    let base = page(&[(21, 5, 8, 7, 0), (14, 21, 16, 7, 0)]);
    render_next(&app, &base, &fp('a'), "Printed 12:34\nat 0x7f00", json!([date(4), address(20)])).await;
    assert_eq!(result(1).await?.0, "added");

    // #2: the footer time differs, drawn in the same place: only its pixels differ, and they're masked.
    send(&app, &token, "c2", "c1", b"%PDF-1.4 invoice two").await;
    let later = page(&[(21, 5, 8, 7, 90), (14, 21, 16, 7, 0)]);
    render_next(&app, &later, &fp('b'), "Printed 12:35\nat 0x7f00", json!([date(4), address(20)])).await;
    let (state, row) = result(2).await?;
    let row = row.expect("the masked page is stored");
    assert_eq!((state.as_str(), row.state.as_str()), ("unchanged", "masked"));
    assert!(masked_labels(&row).await?.contains(&DATE.to_string()));
    // The time dropped out of the page's text too.
    let texts = app::storage::texts::load(&[row.head_text_sha.clone().expect("head text")]).await?;
    assert_eq!(texts.into_values().next().as_deref(), Some("Printed [ignored]\nat [ignored]"));

    // #3: the object's address moved down the page: masked where it was (the base's match) and where it is now (the
    // head's).
    send(&app, &token, "c3", "c1", b"%PDF-1.4 invoice three").await;
    let moved = page(&[(21, 5, 8, 7, 0), (14, 29, 16, 7, 0)]);
    render_next(&app, &moved, &fp('c'), "Printed 12:34\nat 0x7f3a", json!([date(4), address(28)])).await;
    let (state, row) = result(3).await?;
    assert_eq!((state.as_str(), row.expect("stored").state.as_str()), ("unchanged", "masked"));

    // #4: a change outside any match still counts.
    send(&app, &token, "c4", "c1", b"%PDF-1.4 invoice four").await;
    let changed = page(&[(21, 5, 8, 7, 0), (14, 21, 16, 7, 0), (50, 30, 5, 5, 0)]);
    render_next(&app, &changed, &fp('d'), "Printed 12:34\nat 0x7f00", json!([date(4), address(20)])).await;
    assert_eq!(result(4).await?.0, "changed");
    Ok(())
}

#[test]
fn a_render_reads_layouts_only_when_its_key_says_so() {
    use app::domain::projects::{has_text_layout, only_version_differs, with_text_layout};
    assert_eq!(with_text_layout("pdfbox/140dpi/2"), "pdfbox/140dpi+text/2");
    assert_eq!(with_text_layout("pdfbox/140dpi+text/2"), "pdfbox/140dpi+text/2");
    assert!(has_text_layout("pdfbox/140dpi+text/2") && !has_text_layout("pdfbox/140dpi/2"));
    // Drawing a base again only to read its layout is like a renderer update: the pages look the same.
    assert!(only_version_differs("pdfbox/140dpi/2", "pdfbox/140dpi+text/2"));
    assert!(!only_version_differs("pdfbox/140dpi/2", "pdfbox/200dpi+text/2"));
}
