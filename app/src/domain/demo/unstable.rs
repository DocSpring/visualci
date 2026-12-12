//! The screenshots' unstable snapshots (sc-12728), each shot with its (?) open: one whose rerun caught an image before
//! it loaded (`rerun`, with its likely cause), and one whose captures never settled (`capture`).

use super::content::{Screen, WEB_C1, WEB_C2, screen, web_items};
use super::{Item, Seeder};
use crate::domain::unstable::{CAPTURE, RERUN};
use crate::models::Project;

/// The snapshot each branch changes and marks unstable.
const NAME: &str = "signup/1440-light";

impl Seeder<'_> {
    /// `hero-image`: unstable because another build of its commit differed, likely an image that hadn't loaded.
    /// `live-counter`: unstable because the client's captures never settled.
    pub(super) async fn unstable(&self, web: &Project) -> laravel::Result<()> {
        let marks = [
            ("hero-image", "6d7e8f9012345678901a2b3c4d5e6f7081920314", 52, 6, RERUN, Some("image_not_loaded")),
            ("live-counter", "7e8f9012345678901a2b3c4d5e6f708192031425", 53, 7, CAPTURE, None),
        ];
        for (branch, commit, pr, cards, how, cause) in marks {
            let mut items = web_items();
            items[3] = Item::Image { name: NAME, png: screen(720, 450, Screen { cards, ..Screen::default() }) };
            let build = self.build(web, commit, branch, Some(pr), &[WEB_C2, WEB_C1], items).await?;
            let id = build.id;
            let marked = laravel::db::query!(
                "UPDATE snapshots SET unstable = {how}, unstable_cause = {cause} WHERE build_id = {id} AND name = {NAME}"
            )
            .update()
            .await?;
            if marked != 1 {
                return Err(laravel::Error::msg(format!("seed: {branch} has no {NAME} to mark unstable")));
            }
        }
        Ok(())
    }
}
