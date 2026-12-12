//! The screenshots' rejected builds (sc-10003): each says how to clear its rejection. One rejected, one rejected as
//! flaky, and one whose rejection a partial build carries.

use super::content::{Screen, WEB_C1, WEB_C2, screen, web_items};
use super::{At, Item, Seeder};
use crate::domain::review_notes::{Request, review_resolving};
use crate::domain::reviews::Via;
use crate::models::{Build, Project};

/// Reject `build` as Ada's agent, with this reason.
async fn reject(build: &Build, reviewer: i64, reason: Option<&str>) -> laravel::Result<()> {
    let via = Via::default().named(Some("Claude Code"));
    let request = Request { action: "reject", snapshot_ids: None, note: None, resolve: false, reason };
    Box::pin(review_resolving(build.id, Some(reviewer), &via, Some("Claude Code"), request))
        .await?
        .map_err(laravel::Error::msg)?;
    // A change main already has, or none at all, would leave nothing rejected: the shot would show the wrong state
    let reviewed = Build::find_or_fail(build.id).await?;
    if reviewed.review_state != "rejected" {
        return Err(laravel::Error::msg(format!("seed: {} wasn't rejected: {}", build.branch, reviewed.review_state)));
    }
    Ok(())
}

/// web_items with one screen changed: `index` drawn with `cards` cards. The signup screen (3) is one main never
/// changes, so each branch's change is its own (not already on main, nor main's version).
fn changed(index: usize, cards: u32) -> Vec<Item> {
    let mut items = web_items();
    let Item::Image { name, .. } = items[index] else { unreachable!("web_items' first five are screens") };
    items[index] = Item::Image { name, png: screen(720, 450, Screen { cards, ..Screen::default() }) };
    items
}

impl Seeder<'_> {
    /// `signup-button` rejected; `chart-legend` rejected as flaky; `footer-copy` rejected, then pushed again with CI
    /// sending only the dashboard: the partial build carries the rejection, and names the build it came from. Then the
    /// unstable snapshots' branches ([`Seeder::unstable`]).
    pub(super) async fn rejected(&self, web: &Project, reviewer: i64) -> laravel::Result<()> {
        let signup = "293a4b5c6d7e8f9012345678901a2b3c4d5e6f70";
        let build = self.build(web, signup, "signup-button", Some(49), &[WEB_C2, WEB_C1], changed(3, 3)).await?;
        reject(&build, reviewer, None).await?;
        let chart = "3a4b5c6d7e8f9012345678901a2b3c4d5e6f7081";
        let build = self.build(web, chart, "chart-legend", Some(50), &[WEB_C2, WEB_C1], changed(3, 4)).await?;
        reject(&build, reviewer, Some(crate::domain::rejections::FLAKY)).await?;
        let footer = "4b5c6d7e8f9012345678901a2b3c4d5e6f708192";
        let build = self.build(web, footer, "footer-copy", Some(51), &[WEB_C2, WEB_C1], changed(3, 5)).await?;
        reject(&build, reviewer, None).await?;
        let again = "5c6d7e8f9012345678901a2b3c4d5e6f70819203";
        let at = At { commit: again, branch: "footer-copy", pr_number: Some(51), parents: &[footer, WEB_C2, WEB_C1] };
        let mut sent = web_items();
        sent.truncate(1);
        let partial = Box::pin(self.start(web, &at, sent)).await?;
        // A CI run that sent only the screens it rendered (`--subset`)
        let id = partial.id;
        laravel::db::query!("UPDATE builds SET subset = true WHERE id = {id}").update().await?;
        Box::pin(self.finish(Build::find_or_fail(id).await?)).await?;
        Box::pin(self.unstable(web)).await
    }
}
