//! Change groups in the screenshots (sc-12357): Evelyn, admin of Lumen, an organization of her own so no other shot
//! changes. Its `docs` project's main build has five docs pages of different heights. Pull request #3 gives the
//! shared footer a new link on every page, and on the changelog page also changes the title. The four pages with only
//! the footer change are one group, shown once with its count (`app/build/change-group`, opened in
//! `app/build/change-group-open`). The changelog page has a change of its own and is shown on its own row.

use image::RgbaImage;
use laravel::db;
use laravel::model::create;

use super::content::{png, rect};
use super::{Item, Seeder, seed_org, seed_project};
use crate::models::User;

/// A docs page `height` tall: a title, paragraphs of grey lines and a footer of links at the bottom. `new_footer` adds
/// a link to the footer; `retitled` makes the title longer.
fn page(height: u32, new_footer: bool, retitled: bool) -> Vec<u8> {
    let width = 720;
    let mut image = RgbaImage::from_pixel(width, height, image::Rgba([255, 255, 255, 255]));
    rect(&mut image, 32, 28, if retitled { 340 } else { 240 }, 20, [15, 23, 42]);
    let mut y = 76;
    while y + 120 < height {
        for (i, w) in [600, 560, 610, 420].into_iter().enumerate() {
            rect(&mut image, 32, y + i as u32 * 16, w, 8, [203, 213, 225]);
        }
        y += 88;
    }
    // The footer: a rule, then a row of links
    let top = height - 64;
    rect(&mut image, 0, top, width, 1, [226, 232, 240]);
    let links: &[u32] = if new_footer { &[32, 132, 232, 332] } else { &[32, 132, 232] };
    for &x in links {
        rect(&mut image, x, top + 26, 80, 10, [99, 102, 241]);
    }
    png(&image)
}

/// The pages: their names and heights.
const PAGES: [(&str, u32); 5] = [
    ("docs/getting-started", 520),
    ("docs/install", 760),
    ("docs/configuration", 640),
    ("docs/api", 900),
    ("docs/changelog", 580),
];

impl Seeder<'_> {
    pub(super) async fn same_change(&self) -> laravel::Result<()> {
        let evelyn = create!(User {
            pid: laravel::str::uuid7(),
            name: "Evelyn Boyd Granville",
            email: "evelyn@example.com",
            staff: false,
        })
        .await?;
        let id = evelyn.id;
        db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
        let lumen = seed_org("lumen", "Lumen", id).await?;
        let docs = seed_project(&lumen, "docs", "Docs").await?;
        let items = |pr: bool| -> Vec<Item> {
            PAGES
                .iter()
                .map(|&(name, height)| Item::Image { name, png: page(height, pr, pr && name == "docs/changelog") })
                .collect()
        };
        let main = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
        Box::pin(self.build(&docs, main, "main", None, &[], items(false))).await?;
        let pr = "1b2c3d4e5f60718293a4b5c6d7e8f9012345678a";
        Box::pin(self.build(&docs, pr, "new-footer", Some(3), &[main], items(true))).await?;
        Ok(())
    }
}
