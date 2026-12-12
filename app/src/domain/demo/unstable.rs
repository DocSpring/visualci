//! The screenshots' unstable snapshots (sc-12728): Margaret, admin of Kestrel, an organization of her own so no other
//! shot changes. Its `web` project's main build has the signup page. Pull request #1 (`hero-image`) changed it in a
//! rerun that caught an image before it loaded (`rerun`, with that likely cause), and #2 (`live-counter`) in captures
//! that never settled (`capture`). Each is shot with its (?) open (`app/snapshot/unstable-cause`, `-capture`). On #3
//! (`chart-flip`) it came back to the version it had two builds before (A, B, A), so it's marked flaky?
//! (`app/snapshot/flaky`).

use laravel::db;
use laravel::model::create;

use super::content::{Screen, screen};
use super::{Item, Seeder, seed_org, seed_project};
use crate::domain::unstable::{CAPTURE, RERUN};
use crate::models::User;

const NAME: &str = "signup/1440-light";

impl Seeder<'_> {
    pub(super) async fn unstable(&self) -> laravel::Result<()> {
        let margaret = create!(User {
            pid: laravel::str::uuid7(),
            name: "Margaret Hamilton",
            email: "margaret@example.com",
            staff: false
        })
        .await?;
        let id = margaret.id;
        db::query!("UPDATE users SET signup_notified_at = now() WHERE id = {id}").update().await?;
        let kestrel = seed_org("kestrel", "Kestrel", id).await?;
        let web = seed_project(&kestrel, "web", "Web app").await?;
        let signup =
            |cards| vec![Item::Image { name: NAME, png: screen(720, 450, Screen { cards, ..Screen::default() }) }];
        let main = "8f9012345678901a2b3c4d5e6f70819203142536";
        Box::pin(self.build(&web, main, "main", None, &[], signup(5))).await?;
        let marks = [
            ("hero-image", "9012345678901a2b3c4d5e6f7081920314253647", 1, 6, RERUN, Some("image_not_loaded")),
            ("live-counter", "012345678901a2b3c4d5e6f70819203142536475", 2, 7, CAPTURE, None),
        ];
        for (branch, commit, pr, cards, how, cause) in marks {
            let build = Box::pin(self.build(&web, commit, branch, Some(pr), &[main], signup(cards))).await?;
            let build_id = build.id;
            let marked = db::query!(
                "UPDATE snapshots SET unstable = {how}, unstable_cause = {cause} WHERE build_id = {build_id} AND name = {NAME}"
            )
            .update()
            .await?;
            if marked != 1 {
                return Err(laravel::Error::msg(format!("seed: {branch} has no {NAME} to mark unstable")));
            }
        }
        let flip = [
            ("d4e5f60718293a4b5c6d7e8f9012345678a1b2c3", 6),
            ("b2c3d4e5f60718293a4b5c6d7e8f9012345678a1", 7),
            ("c3d4e5f60718293a4b5c6d7e8f9012345678a1b2", 6),
        ];
        for (commit, cards) in flip {
            Box::pin(self.build(&web, commit, "chart-flip", Some(3), &[main], signup(cards))).await?;
        }
        Ok(())
    }
}
