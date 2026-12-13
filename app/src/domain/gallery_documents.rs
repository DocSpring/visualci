//! PDFs a gallery publishes (sc-8888): a group with `pdfs: true` publishes the PDFs its globs match, each as the file
//! at `/g/<org>/<project>/<name>.pdf` and its pages at `/g/<org>/<project>/<name>/page-<n>.png`. The page images are
//! the ones VisualCI compares, from the approved version's render (its renderer and DPI), so publishing draws nothing.
//!
//! They're listed in each group's `documents`, apart from its `items`: the gallery libraries draw every item as an
//! image, and a released version freezes only items, so a PDF stays out of both. See [`super::gallery`].

use std::collections::{HashMap, HashSet};

use crate::models::{Blob, Render};

/// One page of a published PDF: its image as compared (a PNG blob) and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageImage {
    pub sha256: String,
    pub width: i32,
    pub height: i32,
    pub bytes: i64,
}

/// One published PDF.
#[derive(Debug, Clone)]
pub struct Document {
    pub group: String,
    pub name: String,
    pub platform: String,
    /// Its path under the project's gallery: `samples/invoice.pdf`, with `@<platform>` before the extension when the
    /// name is published on more than one platform. Its pages are under the same path without `.pdf`.
    pub path: String,
    pub sha256: String,
    pub bytes: i64,
    /// When this version was approved, as an item's.
    pub since: String,
    /// The build (its number) and snapshot where this version first appeared, as an item's.
    pub snapshot: Option<(i32, laravel::str::Uuid)>,
    /// The DPI its pages were drawn at, from its render's key (`pdfbox/140dpi/1`): a page is `width * 96 / dpi` CSS
    /// pixels wide at its printed size.
    pub dpi: Option<i32>,
    pub pages: Vec<PageImage>,
    pub title: Option<String>,
    pub description: Option<String>,
}

/// A file of a published PDF that a path names: the PDF itself, or one page's image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum File {
    Pdf { sha256: String, filename: String },
    Page { sha256: String },
}

impl Document {
    /// Its path without the file's extension (`.pdf`, or an Office document's, sc-12360).
    fn stem(&self) -> &str {
        let file = self.path.rfind('/').map_or(0, |i| i + 1);
        self.path[file..].rfind('.').map_or(self.path.as_str(), |dot| &self.path[..file + dot])
    }

    /// Page `n`'s path (counted from 1): `samples/invoice/page-1.png`.
    #[must_use]
    pub fn page_path(&self, n: usize) -> String {
        format!("{}/page-{n}.png", self.stem())
    }

    /// Every path it publishes: the PDF's, then each page's.
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        std::iter::once(self.path.clone()).chain((1..=self.pages.len()).map(|n| self.page_path(n))).collect()
    }

    /// The file at a path, if it's this PDF's.
    #[must_use]
    pub fn file_at(&self, path: &str) -> Option<File> {
        if path == self.path {
            let filename = self.path.rsplit('/').next().unwrap_or(&self.path).to_string();
            return Some(File::Pdf { sha256: self.sha256.clone(), filename });
        }
        let n: usize = path.strip_prefix(self.stem())?.strip_prefix("/page-")?.strip_suffix(".png")?.parse().ok()?;
        // `page-01.png` isn't page 1: one URL per page.
        let page = self.pages.get(n.checked_sub(1)?).filter(|_| path == self.page_path(n))?;
        Some(File::Page { sha256: page.sha256.clone() })
    }

    /// Its manifest entry: the PDF's URL and size, and each page's image, every URL with its version.
    #[must_use]
    pub fn manifest(&self, app_url: &str, org: &str, project: &str, snapshot_links: bool) -> serde_json::Value {
        use super::gallery::{item_url, snapshot_url, versioned};
        let pages: Vec<serde_json::Value> = self
            .pages
            .iter()
            .enumerate()
            .map(|(i, p)| {
                serde_json::json!({
                    "url": versioned(&item_url(app_url, org, project, &self.page_path(i + 1)), &p.sha256),
                    "width": p.width, "height": p.height, "bytes": p.bytes, "sha256": p.sha256,
                })
            })
            .collect();
        let mut out = serde_json::json!({
            "name": self.name, "platform": self.platform,
            "url": versioned(&item_url(app_url, org, project, &self.path), &self.sha256),
            "bytes": self.bytes, "sha256": self.sha256, "since": self.since, "dpi": self.dpi, "pages": pages,
        });
        for (key, value) in [("title", &self.title), ("description", &self.description)] {
            value.iter().for_each(|v| out[key] = serde_json::json!(v));
        }
        if let Some((number, pid)) = self.snapshot.filter(|_| snapshot_links) {
            out["snapshot"] = serde_json::json!(snapshot_url(app_url, org, project, number, pid));
        }
        out
    }
}

/// The DPI a renderer key names (`pdfbox/140dpi/1`, `pdfbox/140dpi+text/2`).
fn dpi_of(renderer: &str) -> Option<i32> {
    renderer.split('/').find_map(|part| part.split_once("dpi").and_then(|(dpi, _)| dpi.parse().ok()))
}

/// A PDF snapshot a gallery publishes, before its render and blobs are read.
pub(super) struct Found {
    pub group: String,
    pub entry: Option<visualci_core::gallery_entries::GalleryEntry>,
    pub snapshot_id: i64,
    pub name: String,
    pub platform: String,
    pub source_blob: Option<String>,
    pub render_id: Option<i64>,
    /// Its `since` and snapshot link, worked out with the items'.
    pub since: String,
    pub origin: Option<(i32, laravel::str::Uuid)>,
}

/// The published PDFs: each found PDF with its finished render's pages and their blobs. One without a finished render,
/// or whose PDF or a page has no blob, is left out (the next approved version publishes); so is one whose file would
/// take a path an image has. `platforms` counts each name's platforms across items and PDFs, for the `@<platform>`
/// paths.
///
/// # Errors
/// On a database error.
pub(super) async fn assemble(
    found: Vec<Found>,
    taken_paths: &HashSet<String>,
    platforms: &HashMap<String, usize>,
) -> laravel::Result<Vec<Document>> {
    if found.is_empty() {
        return Ok(vec![]);
    }
    let render_ids: Vec<i64> = found.iter().filter_map(|f| f.render_id).collect();
    let renders: HashMap<i64, Render> = Render::query()
        .filter(Render::id.is_in(render_ids) & Render::state.eq("done"))
        .get()
        .await?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let pages: HashMap<i64, Vec<super::renders::RenderPage>> =
        renders.values().map(|r| (r.id, super::renders::pages(r))).collect();
    let mut shas: Vec<String> = found.iter().filter_map(|f| f.source_blob.clone()).collect();
    shas.extend(pages.values().flatten().map(|p| p.image.clone()));
    shas.sort();
    shas.dedup();
    let mut sizes: HashMap<String, i64> = HashMap::new();
    // An Office document's source is published as itself, with its own extension (sc-12360)
    let mut extensions: HashMap<String, &'static str> = HashMap::new();
    for chunk in shas.chunks(10_000) {
        for b in Blob::query().filter(Blob::sha256.is_in(chunk.to_vec())).get().await? {
            if let Some(ext) = visualci_core::office::extension(&b.content_type) {
                extensions.insert(b.sha256.clone(), ext);
            }
            sizes.insert(b.sha256, b.size);
        }
    }
    let mut out = Vec::new();
    for f in found {
        let Some((render, rendered)) = f.render_id.and_then(|id| Some((renders.get(&id)?, pages.get(&id)?))) else {
            continue;
        };
        let Some((sha256, bytes)) = f.source_blob.and_then(|sha| Some((sha.clone(), *sizes.get(&sha)?))) else {
            continue;
        };
        let images: Option<Vec<PageImage>> = rendered
            .iter()
            .map(|p| {
                Some(PageImage {
                    sha256: p.image.clone(),
                    width: i32::try_from(p.width).ok()?,
                    height: i32::try_from(p.height).ok()?,
                    bytes: *sizes.get(&p.image)?,
                })
            })
            .collect();
        let Some(images) = images.filter(|i| !i.is_empty()) else { continue };
        let ext = extensions.get(&sha256).copied().unwrap_or("pdf");
        let stem = f.name.strip_suffix(&format!(".{ext}")).unwrap_or(&f.name);
        let path = if platforms.get(&f.name).copied().unwrap_or(0) > 1 && !f.platform.is_empty() {
            format!("{stem}@{}.{ext}", f.platform)
        } else {
            format!("{stem}.{ext}")
        };
        let document = Document {
            group: f.group,
            name: f.name,
            platform: f.platform,
            path,
            sha256,
            bytes,
            since: f.since,
            snapshot: f.origin,
            dpi: dpi_of(&render.renderer),
            pages: images,
            title: f.entry.as_ref().and_then(|e| e.title.clone()),
            description: f.entry.as_ref().and_then(|e| e.description.clone()),
        };
        if let Some(clash) = document.paths().into_iter().find(|p| taken_paths.contains(p)) {
            tracing::warn!(snapshot_id = f.snapshot_id, path = %clash, "gallery PDF left out: an image has its path");
            continue;
        }
        out.push(document);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(path: &str, pages: usize) -> Document {
        Document {
            group: "g".into(),
            name: "n".into(),
            platform: String::new(),
            path: path.into(),
            sha256: "pdf".into(),
            bytes: 1,
            since: String::new(),
            snapshot: None,
            dpi: Some(140),
            pages: (0..pages)
                .map(|i| PageImage { sha256: format!("p{}", i + 1), width: 8, height: 8, bytes: 1 })
                .collect(),
            title: None,
            description: None,
        }
    }

    /// An Office document is published as itself, its pages beside it like a PDF's (sc-12360).
    #[test]
    fn an_office_documents_pages_sit_beside_it() {
        let d = document("v1.2/reports/q3.docx", 1);
        assert_eq!(d.paths(), ["v1.2/reports/q3.docx", "v1.2/reports/q3/page-1.png"]);
        assert_eq!(
            d.file_at("v1.2/reports/q3.docx"),
            Some(File::Pdf { sha256: "pdf".into(), filename: "q3.docx".into() })
        );
    }

    #[test]
    fn a_pdf_and_each_of_its_pages_have_one_path() {
        let d = document("samples/invoice.pdf", 2);
        assert_eq!(d.paths(), ["samples/invoice.pdf", "samples/invoice/page-1.png", "samples/invoice/page-2.png"]);
        assert_eq!(
            d.file_at("samples/invoice.pdf"),
            Some(File::Pdf { sha256: "pdf".into(), filename: "invoice.pdf".into() })
        );
        assert_eq!(d.file_at("samples/invoice/page-2.png"), Some(File::Page { sha256: "p2".into() }));
        for path in [
            "samples/invoice/page-3.png",
            "samples/invoice/page-0.png",
            "samples/invoice/page-01.png",
            "samples/invoice/page-1.webp",
            "samples/invoice.png",
            "samples/invoice/page-+1.png",
        ] {
            assert_eq!(d.file_at(path), None, "{path}");
        }
    }

    #[test]
    fn the_dpi_is_read_from_the_render_key() {
        assert_eq!(dpi_of("pdfbox/140dpi/1"), Some(140));
        assert_eq!(dpi_of("pdfbox/72dpi+text/2"), Some(72));
        assert_eq!(dpi_of("odd"), None);
    }
}
