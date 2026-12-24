//! `get_build`'s and `contact_sheet`'s `review` filter (sc-12764): only what's still pending, or only what's been
//! approved or rejected. Agents asked for it under other names (`state`, `filter`) on 9–12 Dec.

use crate::domain::snapshots as snaps;
use crate::models::Snapshot;

/// Which snapshots to list, by their review in this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReviewFilter {
    /// Changes not reviewed in this build, even one with `approved_elsewhere`.
    Pending,
    /// Approved in this build.
    Approved,
    /// Rejected in this build.
    Rejected,
}

impl ReviewFilter {
    /// Whether `snapshot` has this review. `waits`: its build waits for a review (`snapshots::awaits_review`); a
    /// baseline's or an approved build's unreviewed changes wait for nobody, as `stats.pending` counts.
    pub(super) fn lists(self, waits: bool, snapshot: &Snapshot) -> bool {
        match self {
            Self::Pending => waits && snaps::is_change(snapshot) && snapshot.review.is_none(),
            Self::Approved => snapshot.review.as_deref() == Some("approved"),
            Self::Rejected => snapshot.review.as_deref() == Some("rejected"),
        }
    }
}
