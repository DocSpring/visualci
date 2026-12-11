//! PDFs in a public gallery (sc-8888): a group with `pdfs: true` publishes each PDF its globs match as the file and its
//! page images, the approved version's own render, listed under the group's `documents`; a group without it publishes
//! none of them.

use crate::gallery::header;
pub(crate) use crate::gallery::{World, world};
use crate::renderer::draw_next_as;
use app::domain::{gallery, reviews};
use app::models::Build;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn pdf(text: &str) -> Vec<u8> {
    format!("%PDF-1.4 gallery test {text}").into_bytes()
}

/// A PDF test's builds, on [`World`].
pub(crate) trait Pdfs {
    async fn build_pdf(
        &self,
        app: &Application,
        commit: &str,
        parents: &[&str],
        text: &str,
        pdfs: bool,
        seed: u8,
    ) -> Build;
    async fn credits(&self) -> i64;
}

impl Pdfs for World {
    /// A finished CI build on main of `samples/invoice.pdf` (with `text`) and `samples/home`, whose visualci.yml has one
    /// group over `samples/**`, with `pdfs` as given. A PDF not drawn before is drawn with two pages (`seed` their
    /// colour).
    async fn build_pdf(
        &self,
        app: &Application,
        commit: &str,
        parents: &[&str],
        text: &str,
        pdfs: bool,
        seed: u8,
    ) -> Build {
        let auth = format!("Bearer {}", self.token);
        let gallery = json!({ "groups": [{ "name": "Samples", "include": ["samples/**"], "pdfs": pdfs }] });
        let created = app
            .post("/api/v1/builds")
            .header("authorization", &auth)
            .json(json!({
                "commit": commit, "branch": "main", "parent_commits": parents, "mode": "ci",
                "config": { "gallery": gallery },
            }))
            .await;
        created.assert_ok();
        let id = created.json()["id"].as_str().unwrap().to_string();
        let (pdf, png) = (pdf(text), crate::gallery::png([255, 0, 0]));
        let (pdf_sha, png_sha) = (visualci_core::sha256_hex(&pdf), visualci_core::sha256_hex(&png));
        let registered = app
            .post(format!("/api/v1/builds/{id}/snapshots"))
            .header("authorization", &auth)
            .json(json!({ "snapshots": [
                { "name": "samples/invoice.pdf", "kind": "document", "fingerprint": pdf_sha, "sha256": pdf_sha,
                  "size": pdf.len(), "content_type": "application/pdf" },
                { "name": "samples/home", "kind": "image", "sha256": png_sha, "size": png.len(),
                  "content_type": "image/png",
                  "fingerprint": visualci_core::image_hash::fingerprint_bytes(&png).unwrap() },
            ]}))
            .await;
        registered.assert_ok();
        for (s, (bytes, kind)) in registered.json()["snapshots"]
            .as_array()
            .unwrap()
            .iter()
            .zip([(pdf, "application/pdf"), (png, "image/png")])
        {
            if let Some(url) = s["upload_url"].as_str() {
                crate::renderer::put(url, bytes, kind).await;
            }
        }
        let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
        if done.json()["state"] == "processing" {
            draw_next_as(app, 2, seed, true).await;
        }
        let pid: laravel::str::Uuid = id.parse().unwrap();
        let build = Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap();
        assert_eq!(build.state, "completed", "{}", done.text());
        build
    }

    async fn credits(&self) -> i64 {
        self.gallery_credits().await.1
    }
}

#[laravel::test]
async fn a_group_with_pdfs_publishes_each_pdf_and_its_page_images(app: Application) -> laravel::Result<()> {
    // On the heap: this test's future is larger than a test thread's stack.
    Box::pin(published(app)).await
}

async fn published(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let base = format!("/g/{}/web", w.org.slug);
    let first = w.build_pdf(&app, "A", &[], "first", true, 1).await;

    // The manifest: the image in `items` as always, and the PDF in `documents` with its two pages
    let manifest: Value = app.get(format!("{base}/gallery.json")).await.json().clone();
    let group = &manifest["groups"][0];
    assert_eq!(group["items"].as_array().map(Vec::len), Some(1), "{manifest}");
    assert_eq!(group["items"][0]["name"], "samples/home");
    let document = &group["documents"][0];
    assert_eq!(document["name"], "samples/invoice.pdf", "{manifest}");
    let pdf_sha = visualci_core::sha256_hex(&pdf("first"));
    assert_eq!(document["sha256"], pdf_sha.as_str());
    assert_eq!(document["bytes"], pdf("first").len());
    assert_eq!(document["dpi"], 140);
    assert!(
        document["url"].as_str().unwrap().ends_with(&format!("{base}/samples/invoice.pdf?v={}", &pdf_sha[..12])),
        "{document}"
    );
    let pages = document["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 2, "{document}");
    for (n, page) in pages.iter().enumerate() {
        let url = page["url"].as_str().unwrap();
        assert!(url.contains(&format!("{base}/samples/invoice/page-{}.png?v=", n + 1)), "{page}");
        assert_eq!((page["width"].clone(), page["height"].clone()), (json!(8), json!(8)));
        assert!(page["bytes"].as_i64().unwrap() > 0, "{page}");
    }

    // The PDF: a download, its type from its bytes, and a credit
    let file = app.get(format!("{base}/samples/invoice.pdf")).await;
    file.assert_ok();
    assert_eq!(header(&file, "content-type"), "application/pdf");
    assert_eq!(header(&file, "content-disposition"), "attachment; filename=\"invoice.pdf\"");
    assert_eq!(header(&file, "x-content-type-options"), "nosniff");
    assert_eq!(header(&file, "etag"), format!("\"{pdf_sha}\""));
    assert_eq!(file.text().into_bytes(), pdf("first"));
    assert_eq!(w.credits().await, 1);

    // A page: the PNG VisualCI compares, and a credit. A page past the last, or named another way, is a 404 and free.
    let page = app.get(format!("{base}/samples/invoice/page-2.png")).await;
    page.assert_ok();
    assert_eq!(header(&page, "content-type"), "image/png");
    assert_eq!(header(&page, "etag"), format!("\"{}\"", pages[1]["sha256"].as_str().unwrap()));
    assert_eq!(w.credits().await, 2);
    for path in ["samples/invoice/page-3.png", "samples/invoice/page-0.png", "samples/invoice/page-01.png"] {
        app.get(format!("{base}/{path}")).await.assert_status(404);
    }
    assert_eq!(w.credits().await, 2);

    // An approval's purge covers the PDF and every page
    let urls = gallery::stale_urls("https://app.visualci.test", &first).await?;
    let host = format!("https://app.visualci.test{base}");
    for path in ["samples/invoice.pdf", "samples/invoice/page-1.png", "samples/invoice/page-2.png"] {
        assert!(urls.contains(&format!("{host}/{path}")), "{path} in {urls:?}");
    }

    // The settings list it, with its pages
    let listed = gallery::public_list("https://app.visualci.test", &w.org.slug, &w.project).await?;
    assert_eq!(listed["documents"][0]["pages"], 2, "{listed}");
    assert_eq!(listed["documents"][0]["url"], format!("{host}/samples/invoice.pdf"));

    // A changed PDF waits for its review: the approved one is still served
    let changed = w.build_pdf(&app, "B", &["A"], "second", true, 50).await;
    assert_eq!(changed.review_state, "pending");
    let still = app.get(format!("{base}/samples/invoice.pdf")).await;
    assert_eq!(header(&still, "etag"), format!("\"{pdf_sha}\""), "an unapproved change isn't published");
    let approved = Box::pin(reviews::review(changed, None, &reviews::Via::default(), "approve", None, None))
        .await?
        .expect("approved");
    let now = app.get(format!("{base}/samples/invoice.pdf")).await;
    assert_eq!(header(&now, "etag"), format!("\"{}\"", visualci_core::sha256_hex(&pdf("second"))));
    assert!(
        gallery::stale_urls("https://app.visualci.test", &approved)
            .await?
            .contains(&format!("{host}/samples/invoice.pdf"))
    );

    // Without `pdfs`, the group publishes its images only
    w.build_pdf(&app, "C", &["B"], "second", false, 50).await;
    let manifest: Value = app.get(format!("{base}/gallery.json")).await.json().clone();
    assert!(manifest["groups"][0].get("documents").is_none(), "{manifest}");
    assert_eq!(manifest["groups"][0]["items"].as_array().map(Vec::len), Some(1));
    app.get(format!("{base}/samples/invoice.pdf")).await.assert_status(404);
    app.get(format!("{base}/samples/invoice/page-1.png")).await.assert_status(404);
    Ok(())
}
