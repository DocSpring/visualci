//! Build groups (sc-8868, docs/design-storage.md): a large suite's snapshot names in groups, each checked by hash
//! against its baseline, and read from the build that holds it when unchanged.

use visualci_core::manifest::Grouping;

/// The grouping a build used: the client's `group_depth`, else all but the last two path segments.
#[must_use]
pub fn grouping(depth: Option<i32>) -> Grouping {
    match depth {
        Some(n) if n > 0 => Grouping::Depth(usize::try_from(n).unwrap_or(1)),
        _ => Grouping::AllButLastTwo,
    }
}
