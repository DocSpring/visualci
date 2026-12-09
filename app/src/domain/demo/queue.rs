//! The screenshots' merge queue builds: one whose pull request's approval didn't carry, and a group that settles by
//! composition.

use super::content::{Screen, WEB_C1, WEB_C2, help_text, screen, web_items};
use super::{At, Item, Seeder, error};
use crate::models::Project;

impl Seeder<'_> {
    /// For the screenshots: main moves on (a third card on a taller settings page, approved), then #41 enters the merge
    /// queue. Its footer over the new page is a diff nobody reviewed, so its approval doesn't carry, and the snapshot
    /// page says why (`not_carried`). Taller, so the footer moved: had main changed only the cards, the footer's region
    /// would be #41's as approved, and the change would settle by composition.
    pub(super) async fn queued_after_main_moved(&self, web: &Project, reviewer: i64) -> laravel::Result<()> {
        let (c1, c2, base) = (WEB_C1, WEB_C2, web_items);
        let settings = |footer| Item::Image {
            name: "settings/1440-light",
            png: screen(720, 480, Screen { cards: 3, footer, ..Screen::default() }),
        };
        let mut moved = base();
        moved[2] = settings(false);
        let c5 = "e5f60718293a4b5c6d7e8f9012345678901a2b3d";
        let main = self.build(web, c5, "main", None, &[c2, c1], moved).await?;
        Box::pin(crate::domain::reviews::review(
            main,
            Some(reviewer),
            &crate::domain::reviews::Via::default(),
            "approve",
            None,
            None,
        ))
        .await?
        .map_err(error)?;
        let mut queued = base();
        queued[2] = settings(true);
        let queue = format!("gh-readonly-queue/main/pr-41-{c5}");
        let c6 = "f60718293a4b5c6d7e8f9012345678901a2b3c4e";
        self.build(web, c6, &queue, None, &[c5, c2, c1], queued).await?;
        Ok(())
    }

    /// For the screenshots, after [`Seeder::queued_after_main_moved`]: #43 turns the settings page's button green and
    /// #44 drops its third card (not #41's footer, so no page here is also #41's), each from main's newest commit and approved on its build (7 and 8). The merge queue groups
    /// them: #44's entry (10) concludes first, over main, showing both changes, which neither approved as a whole, and
    /// settles by composition; #43's (9) then carries #43's approval, so its build page says "Settled: made of PR #43's and PR #44's approved
    /// changes".
    pub(super) async fn queued_composed(&self, web: &Project, reviewer: i64) -> laravel::Result<()> {
        let (c1, c2, base) = (WEB_C1, WEB_C2, web_items);
        let c5 = "e5f60718293a4b5c6d7e8f9012345678901a2b3d";
        let items = |button: bool, cards: u32| {
            let mut items = base();
            let button = if button { [22, 163, 74] } else { Screen::default().button };
            let page = Screen { cards, footer: false, button, ..Screen::default() };
            items[2] = Item::Image { name: "settings/1440-light", png: screen(720, 480, page) };
            items
        };
        let via = crate::domain::reviews::Via::default();
        for (pr, commit, branch, button, cards) in [
            (43, "a7b8c9d0e1f2031425364758697a8b9c0d1e2f30", "green-save-button", true, 3),
            (44, "b8c9d0e1f2031425364758697a8b9c0d1e2f3041", "two-settings-cards", false, 2),
        ] {
            let built = self.build(web, commit, branch, Some(pr), &[c5, c2, c1], items(button, cards)).await?;
            Box::pin(crate::domain::reviews::review(built, Some(reviewer), &via, "approve", None, None))
                .await?
                .map_err(error)?;
        }
        let (c9, c10) = ("c9d0e1f2031425364758697a8b9c0d1e2f304152", "d0e1f2031425364758697a8b9c0d1e2f30415263");
        // #44's entry concludes before #43's (the group's builds run at once), so it compares with main
        let first = format!("gh-readonly-queue/main/pr-43-{c5}");
        let at = At { commit: c9, branch: &first, pr_number: None, parents: &[c5, c2, c1] };
        let first = Box::pin(self.start(web, &at, items(true, 3))).await?;
        let second = format!("gh-readonly-queue/main/pr-44-{c5}");
        self.build(web, c10, &second, None, &[c9, c5, c2, c1], items(true, 2)).await?;
        Box::pin(self.finish(first)).await?;
        Ok(())
    }

    /// For the screenshots, after the other web builds (so their numbers stay): #46 adds a signup card and a pricing
    /// card, approved, and merges; main's build of the merge has them. #47's build, of a branch that left main before
    /// that merge but built on main's tip (as a pull request's CI does), shows them as changes beside its own change to
    /// the CLI's help: its build page counts them apart, "2 of these changes are already on main" (`on_main`), approved
    /// as main's while its own waits. #48's, of another branch that left main then and changed nothing itself, has only
    /// main's changes: it concludes approved, "These 2 changes are already on main …, approved there".
    pub(super) async fn already_on_main(&self, web: &Project, reviewer: i64) -> laravel::Result<()> {
        let (c1, c2, base) = (WEB_C1, WEB_C2, web_items);
        let c5 = "e5f60718293a4b5c6d7e8f9012345678901a2b3d";
        let merged = |own: bool| {
            let mut items = base();
            if own {
                items[8] = Item::Text { name: "cli/help.txt", content_type: "text/plain", text: help_text(true) };
            }
            items[2] = Item::Image {
                name: "settings/1440-light",
                png: screen(720, 480, Screen { cards: 3, ..Screen::default() }),
            };
            items[3] = Item::Image {
                name: "signup/1440-light",
                png: screen(720, 450, Screen { cards: 2, ..Screen::default() }),
            };
            items[4] = Item::Image {
                name: "pricing/1440-light",
                png: screen(720, 450, Screen { cards: 3, ..Screen::default() }),
            };
            items
        };
        let head = "e1f2031425364758697a8b9c0d1e2f3041526374";
        let theirs = self.build(web, head, "more-cards", Some(46), &[c5, c2, c1], merged(false)).await?;
        let via = crate::domain::reviews::Via::default();
        Box::pin(crate::domain::reviews::review(theirs, Some(reviewer), &via, "approve", None, None))
            .await?
            .map_err(error)?;
        let merge = "f2031425364758697a8b9c0d1e2f304152637485";
        crate::domain::baselines::record_merge(web.id, "more-cards", "main", merge, Some(head)).await?;
        self.build(web, merge, "main", None, &[head, c5, c2, c1], merged(false)).await?;
        let c = "03142536475869708a9b0c1d2e3f405162738495";
        self.build(web, c, "cli-help", Some(47), &[c5, c2, c1], merged(true)).await?;
        let behind = "1425364758697a8b9c0d1e2f3041526374859607";
        self.build(web, behind, "footer-links", Some(48), &[c5, c2, c1], merged(false)).await?;
        Ok(())
    }
}
