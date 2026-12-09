//! The screenshots' derived snapshots (visualci.yml `derived`): the blog's landing page shows two of its app's screens.
//! Main approves the screens and the landing page; then #12 turns the dashboard's button green, which changes the
//! landing page where it shows the dashboard, and adds a pricing page showing the settings screen. The snapshot page
//! outlines where each picture draws its sources (`app/snapshot/derived-changed`, `app/snapshot/derived-added`).

use image::RgbaImage;
use laravel::db;

use super::content::{Screen, png, rect, screen};
use super::{At, Item, Seeder, error};
use crate::models::{Build, Project};

/// Every `site/` page is a picture of `app/` screens.
fn config() -> serde_json::Value {
    serde_json::json!({ "derived": [{ "snapshots": "site/*", "from": "app/*" }] })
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

/// Where a picture draws each source, as the uploader sends it (`meta.derived_rects`): screens are 480 by 300.
fn rects(tiles: &[(u32, u32, &str)]) -> serde_json::Value {
    let list: Vec<_> = tiles.iter().map(|&(x, y, source)| serde_json::json!([x, y, 480, 300, source])).collect();
    serde_json::json!({ "derived_rects": list })
}

impl Seeder<'_> {
    /// The blog's two derived builds, after its first: see the module's doc.
    pub(super) async fn derived_builds(&self, blog: &Project, reviewer: i64) -> laravel::Result<()> {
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
        ];
        let at =
            At { commit: c1, branch: "main", pr_number: None, parents: &["1111111111111111111111111111111111111111"] };
        let main = self.derived_build(blog, &at, items, &[("site/landing", &landing_at)]).await?;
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
        ];
        let pricing_at = rects(&[(40, 160, "app/settings")]);
        let at = At {
            commit: "3333333333333333333333333333333333333333",
            branch: "green-dashboard",
            pr_number: Some(12),
            parents: &[c1],
        };
        let metas = [("site/landing", &landing_at), ("site/pricing", &pricing_at)];
        self.derived_build(blog, &at, items, &metas).await?;
        Ok(())
    }

    /// A build sent with [`config`] as its visualci.yml and each picture's rectangles in its `meta`, as the CLI sends.
    async fn derived_build(
        &self,
        blog: &Project,
        at: &At<'_>,
        items: Vec<Item>,
        metas: &[(&str, &serde_json::Value)],
    ) -> laravel::Result<Build> {
        let build = Box::pin(self.start(blog, at, items)).await?;
        let (id, config) = (build.id, config());
        db::query!("UPDATE builds SET config = {config} WHERE id = {id}").update().await?;
        for &(name, meta) in metas {
            db::query!("UPDATE snapshots SET meta = {meta} WHERE build_id = {id} AND name = {name}").update().await?;
        }
        Box::pin(self.finish(Build::find_or_fail(id).await?)).await
    }
}
