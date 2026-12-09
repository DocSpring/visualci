//! The screenshots' build held because the branch's newest build isn't in its history (`reruns::Held::LeftOut`).

use super::content::{Screen, WEB_C1, WEB_C2, screen, web_items};
use super::{At, Item, Seeder};
use crate::models::{Build, Project};

impl Seeder<'_> {
    /// For the screenshots: `pricing-copy` changes the settings page, waiting for a review. The branch is rebased onto
    /// main, and CI skips the suite but for one screen: a subset build whose history leaves the old build out. Nothing
    /// stale is compared, and it waits for a review, saying why.
    pub(super) async fn rebased_after_a_change(&self, web: &Project) -> laravel::Result<()> {
        // Four cards: main has approved three by now (`queued_after_main_moved`), so three would be no change at all.
        let mut changed = web_items();
        changed[2] = Item::Image {
            name: "settings/1440-light",
            png: screen(720, 480, Screen { cards: 4, ..Screen::default() }),
        };
        let before = "0718293a4b5c6d7e8f9012345678901a2b3c4d5f";
        self.build(web, before, "pricing-copy", Some(48), &[WEB_C2, WEB_C1], changed).await?;
        let rebased = "18293a4b5c6d7e8f9012345678901a2b3c4d5e6f";
        let at = At { commit: rebased, branch: "pricing-copy", pr_number: Some(48), parents: &[WEB_C2, WEB_C1] };
        let mut skipped = web_items();
        skipped.truncate(1);
        let build = Box::pin(self.start(web, &at, skipped)).await?;
        // A CI run that sent only the screens it rendered (`--subset`).
        let id = build.id;
        laravel::db::query!("UPDATE builds SET subset = true WHERE id = {id}").update().await?;
        Box::pin(self.finish(Build::find_or_fail(id).await?)).await?;
        Ok(())
    }
}
