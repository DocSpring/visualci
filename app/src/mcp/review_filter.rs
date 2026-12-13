//! `get_build`'s and `contact_sheet`'s `review` filter (sc-12764): only what's still pending, or only what's been
//! approved or rejected. Agents asked for it under other names (`state`, `filter`) on 9–12 Dec.

use crate::domain::snapshots as snaps;
use crate::models::Snapshot;

/// The `review` filter asked for, or the refusal for one that isn't `pending`, `approved` or `rejected`.
pub(super) fn parse(review: Option<&str>) -> Result<Option<&str>, String> {
    match review.map(str::trim).filter(|r| !r.is_empty()) {
        None => Ok(None),
        Some(r @ ("pending" | "approved" | "rejected")) => Ok(Some(r)),
        Some(other) => Err(format!("review is pending, approved or rejected, not {other:?}")),
    }
}

/// Whether `snapshot` has the review `review` names: `pending` is a change nobody has reviewed.
pub(super) fn reviewed_as(snapshot: &Snapshot, review: &str) -> bool {
    match review {
        "pending" => snaps::is_change(snapshot) && snapshot.review.is_none(),
        verdict => snapshot.review.as_deref() == Some(verdict),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_filter_is_pending_approved_or_rejected() {
        assert_eq!(parse(None), Ok(None));
        assert_eq!(parse(Some(" pending ")), Ok(Some("pending")));
        assert_eq!(parse(Some("")), Ok(None));
        assert_eq!(parse(Some("waiting")), Err("review is pending, approved or rejected, not \"waiting\"".to_string()));
    }
}
