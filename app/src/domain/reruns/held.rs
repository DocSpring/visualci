//! Why a CI subset build waits for a review although it carries nothing from the branch's previous build: that build
//! isn't in its history ([`Held::LeftOut`]), or it's itself waiting for a review it can't pass on ([`Held::Waiting`]).
//! Either way the build never passes on the baseline while the branch has a change nobody approved (sc-9763).

use std::collections::HashSet;

use super::{Carry, previous, superseder, unreviewed_rows};
use crate::domain::snapshots::is_config_item;
use crate::models::Build;

/// What holds the build, and the build that holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    /// The branch's newest build isn't in this commit's history (a rebase, a force-push, past what the history sent
    /// reaches), and it has `changes` unreviewed changes, or (`None`) it hasn't finished, or failed.
    LeftOut { number: i32, changes: Option<usize> },
    /// The previous build was itself held, waiting for a review, with no change of its own to carry: this build waits
    /// for it in turn, or the next push would pass where it didn't.
    Waiting { number: i32 },
}

impl Held {
    /// The build's warning: one line, saying why and what to do. The build page links "Build #N", and explains beside a
    /// left-out one what leaves a build out of the history (`HeldNotice`).
    #[must_use]
    pub fn warning(&self) -> String {
        match *self {
            Self::LeftOut { number, changes: Some(1) } => format!(
                "Build #{number} isn't in this commit's history: its unreviewed change isn't shown. Re-run the suite or \
                 approve."
            ),
            Self::LeftOut { number, changes: Some(changes) } => format!(
                "Build #{number} isn't in this commit's history: its {changes} unreviewed changes aren't shown. Re-run the \
                 suite or approve."
            ),
            Self::LeftOut { number, changes: None } => format!(
                "Build #{number} isn't in this commit's history and hasn't passed: its result isn't shown. Re-run the \
                 suite or approve."
            ),
            Self::Waiting { number } => format!(
                "Build #{number} is still waiting for a review that this run doesn't show. Re-run the suite or approve."
            ),
        }
    }
}

/// What holds a CI subset build whose previous build in its history is `previous` (its newest completed one), if
/// anything.
pub(super) async fn of(
    build: &Build,
    previous: Option<&Build>,
    seen: &HashSet<(String, String)>,
    carry: &Carry,
) -> laravel::Result<Option<Held>> {
    if let Some(newest) = previous::left_out(build).await? {
        let number = newest.number;
        if newest.state != "completed" || newest.conclusion.as_deref() == Some("failed") {
            return Ok(Some(Held::LeftOut { number, changes: None }));
        }
        let changes = unreviewed_rows(&newest, seen, carry, false).await?.len();
        if changes > 0 {
            return Ok(Some(Held::LeftOut { number, changes: Some(changes) }));
        }
        if waiting_without_changes(&newest).await? {
            return Ok(Some(Held::LeftOut { number, changes: None }));
        }
        return Ok(None);
    }
    match previous {
        Some(p) if waiting_without_changes(p).await? => Ok(Some(Held::Waiting { number: p.number })),
        _ => Ok(None),
    }
}

/// The build waits for a review (or was rejected) with no change of its own: it was held, and nothing it sent shows
/// why. A later approval that superseded it settles it.
async fn waiting_without_changes(build: &Build) -> laravel::Result<bool> {
    if !matches!(build.review_state.as_str(), "pending" | "rejected") {
        return Ok(false);
    }
    let settled = superseder(build.clone()).await?;
    if settled.id != build.id && matches!(settled.review_state.as_str(), "approved" | "auto_approved") {
        return Ok(false);
    }
    let rows = crate::domain::snapshots::of_build(build.id).await?;
    Ok(!rows.iter().any(|s| matches!(s.state.as_str(), "changed" | "added" | "removed") && !is_config_item(s)))
}

#[cfg(test)]
mod tests {
    use super::Held;

    #[test]
    fn the_warning_counts_one_change_or_several() {
        let one = Held::LeftOut { number: 15, changes: Some(1) }.warning();
        assert_eq!(
            one,
            "Build #15 isn't in this commit's history: its unreviewed change isn't shown. Re-run the suite or approve."
        );
        let two = Held::LeftOut { number: 15, changes: Some(2) }.warning();
        assert_eq!(
            two,
            "Build #15 isn't in this commit's history: its 2 unreviewed changes aren't shown. Re-run the suite or \
             approve."
        );
    }
}
