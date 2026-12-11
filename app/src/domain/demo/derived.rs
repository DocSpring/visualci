//! The screenshots' derived snapshots (visualci.yml `derived`): Acme's marketing site, whose landing page shows two of
//! its app's screens.
//! Main approves the screens and the landing page; then #12 turns the dashboard's button green, which changes the
//! landing page where it shows the dashboard, and adds a pricing page showing the settings screen. The snapshot page
//! outlines where each picture draws its sources (`app/snapshot/derived-changed`, `app/snapshot/derived-added`).
//! #12 also adds a callout near the top of the getting-started guide, which moves the rest down 20 px, and rewords a
//! line further down: one moved block, with the reworded line boxed inside it (`app/snapshot/moved-block`, sc-9079).
//! Its FAQ page's answer panels go from a light grey to a lighter one, under the page's 0.1 threshold at every pixel:
//! two faint areas, outlined and counted (`app/snapshot/faint-area`, sc-11840).
//! Its press kit's PDFs are real pages (visualcihq/visualci-feature-sheet, drawn at 140 dpi). #12 removes a rule above
//! the feature sheet's first heading, which moves the rest up 23.4 px: a fraction of a pixel, so no row matches, and one
//! moved block is found by its ink, with only the rule boxed (`app/snapshot/moved-pdf`). It also lengthens the fact
//! sheet's first paragraph by a line, moving the rest down: the paragraph boxed, the rest one block
//! (`app/snapshot/moved-pdf-changed`, sc-12478).

use image::RgbaImage;
use laravel::db;

use super::content::{PdfPage, Screen, png, rect, screen};
use super::{At, Item, Seeder, error};
use crate::models::{Build, Project};

/// Every `site/` page is a picture of `app/` screens.
fn config() -> serde_json::Value {
    serde_json::json!({ "derived": [{ "snapshots": "site/*", "from": "app/*" }], "threshold": { "docs/faq": 0.1 } })
}

/// A made-up marketing page: a dark hero band and, under it, each screen drawn at its place.
fn page(w: u32, h: u32, tiles: &[(u32, u32, &[u8])]) -> laravel::Result<Vec<u8>> {
    let mut image = RgbaImage::from_pixel(w, h, image::Rgba([255, 255, 255, 255]));
    rect(&mut image, 0, 0, w, 140, [30, 27, 75]);
    rect(&mut image, 40, 44, w / 3, 22, [224, 231, 255]);
    rect(&mut image, 40, 80, w / 2, 10, [165, 180, 252]);
    for &(x, y, shot) in tiles {
        let tile = image::load_from_memory(shot).map_err(error)?;
        rect(&mut image, x - 1, y - 1, tile.width() + 2, tile.height() + 2, [203, 213, 225]);
        image::imageops::overlay(&mut image, &tile.to_rgba8(), i64::from(x), i64::from(y));
    }
    Ok(png(&image))
}

/// A press kit PDF's one page, a real render (`crates/visualci-core/tests/fixtures/moves`), as main has it or as #12
/// changes it.
fn press(render: &'static [u8]) -> Vec<PdfPage> {
    let lines = vec!["Works with your CI", "Free for open source", "A public gallery", "Get started"];
    vec![PdfPage { lines, accent: [79, 70, 229], size: [1156, 1637], glyph: 6, render: Some(render) }]
}

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../crates/visualci-core/tests/fixtures/moves/", $name))
    };
}

/// A docs page: a title, then paragraphs of grey lines. `callout` adds a 20 px note under the title, moving the rest
/// down; `reworded` makes one line of the third paragraph shorter.
fn guide(callout: bool, reworded: bool) -> Vec<u8> {
    let mut image = RgbaImage::from_pixel(720, 450, image::Rgba([255, 255, 255, 255]));
    rect(&mut image, 32, 28, 260, 20, [15, 23, 42]);
    let mut y = 72;
    if callout {
        rect(&mut image, 32, y - 6, 656, 14, [220, 252, 231]);
        rect(&mut image, 40, y - 2, 300, 6, [22, 163, 74]);
        y += 20;
    }
    for (p, lines) in [5u32, 4, 6, 3].into_iter().enumerate() {
        for i in 0..lines {
            let last = i + 1 == lines;
            let mut w = if last {
                220 + 60 * u32::try_from(p).unwrap_or(0)
            } else {
                640 - (i * 37 + 53 * u32::try_from(p).unwrap_or(0)) % 90
            };
            if reworded && p == 2 && i == 1 {
                w = 410;
            }
            rect(&mut image, 32, y, w, 8, [100, 116, 139]);
            y += 16;
        }
        y += 14;
    }
    png(&image)
}

/// A docs page of questions, each answered in a panel of `panel`'s grey.
fn faq(panel: [u8; 3]) -> Vec<u8> {
    let mut image = RgbaImage::from_pixel(720, 450, image::Rgba([255, 255, 255, 255]));
    rect(&mut image, 32, 28, 200, 20, [15, 23, 42]);
    for (i, y) in [76u32, 256].into_iter().enumerate() {
        rect(&mut image, 32, y, 300 + 90 * u32::try_from(i).unwrap_or(0), 10, [15, 23, 42]);
        rect(&mut image, 32, y + 24, 656, 136, panel);
        for line in 0..5 {
            rect(&mut image, 52, y + 44 + line * 20, 600 - (line * 47) % 140, 8, [100, 116, 139]);
        }
    }
    png(&image)
}

/// Where a picture draws each source, as the uploader sends it (`meta.derived_rects`): screens are 480 by 300.
fn rects(tiles: &[(u32, u32, &str)]) -> serde_json::Value {
    let list: Vec<_> = tiles.iter().map(|&(x, y, source)| serde_json::json!([x, y, 480, 300, source])).collect();
    serde_json::json!({ "derived_rects": list })
}

impl Seeder<'_> {
    /// The marketing site's two builds: see the module's doc.
    pub(super) async fn derived_builds(&self, site: &Project, reviewer: i64) -> laravel::Result<()> {
        let dashboard = |button| screen(480, 300, Screen { cards: 2, button, ..Screen::default() });
        let settings = screen(480, 300, Screen { cards: 1, ..Screen::default() });
        let blue = dashboard([37, 99, 235]);
        let landing = |shot: &[u8]| page(1100, 480, &[(40, 160, shot), (580, 160, &settings)]);
        let landing_at = rects(&[(40, 160, "app/dashboard"), (580, 160, "app/settings")]);
        let c1 = "2222222222222222222222222222222222222222";
        let items = vec![
            Item::Image { name: "app/dashboard", png: blue.clone() },
            Item::Image { name: "app/settings", png: settings.clone() },
            Item::Image { name: "site/landing", png: landing(&blue)? },
            Item::Image { name: "docs/getting-started", png: guide(false, false) },
            Item::Image { name: "docs/faq", png: faq([240, 242, 245]) },
            Item::Pdf { name: "press/feature-sheet.pdf", pages: press(fixture!("sheet-base.png")) },
            Item::Pdf { name: "press/fact-sheet.pdf", pages: press(fixture!("sheet-head.png")) },
        ];
        let at = At { commit: c1, branch: "main", pr_number: None, parents: &[] };
        let main = self.derived_build(site, &at, items, &[("site/landing", &landing_at)]).await?;
        let via = crate::domain::reviews::Via::default();
        Box::pin(crate::domain::reviews::review(main, Some(reviewer), &via, "approve", None, None))
            .await?
            .map_err(error)?;
        let green = dashboard([22, 163, 74]);
        let items = vec![
            Item::Image { name: "app/dashboard", png: green.clone() },
            Item::Image { name: "app/settings", png: settings.clone() },
            Item::Image { name: "site/landing", png: landing(&green)? },
            Item::Image { name: "site/pricing", png: page(560, 480, &[(40, 160, &settings)])? },
            Item::Image { name: "docs/getting-started", png: guide(true, true) },
            Item::Image { name: "docs/faq", png: faq([250, 251, 252]) },
            Item::Pdf { name: "press/feature-sheet.pdf", pages: press(fixture!("sheet-head.png")) },
            Item::Pdf { name: "press/fact-sheet.pdf", pages: press(fixture!("reworded-head.png")) },
        ];
        let pricing_at = rects(&[(40, 160, "app/settings")]);
        let at = At {
            commit: "3333333333333333333333333333333333333333",
            branch: "green-dashboard",
            pr_number: Some(12),
            parents: &[c1],
        };
        let metas = [("site/landing", &landing_at), ("site/pricing", &pricing_at)];
        self.derived_build(site, &at, items, &metas).await?;
        Ok(())
    }

    /// A build sent with [`config`] as its visualci.yml and each picture's rectangles in its `meta`, as the CLI sends.
    async fn derived_build(
        &self,
        site: &Project,
        at: &At<'_>,
        items: Vec<Item>,
        metas: &[(&str, &serde_json::Value)],
    ) -> laravel::Result<Build> {
        let build = Box::pin(self.start(site, at, items)).await?;
        let (id, config) = (build.id, config());
        db::query!("UPDATE builds SET config = {config} WHERE id = {id}").update().await?;
        for &(name, meta) in metas {
            db::query!("UPDATE snapshots SET meta = {meta} WHERE build_id = {id} AND name = {name}").update().await?;
        }
        Box::pin(self.finish(Build::find_or_fail(id).await?)).await
    }
}
