//! Review's lines in the terminal agree with their counts.

use super::{approved_line, opening};

#[test]
fn the_opening_line_agrees_with_its_count() {
    assert_eq!(opening(0, 1), "The snapshot matches its reference. Look through it");
    assert_eq!(opening(0, 4), "All 4 snapshots match their references. Look through them");
    assert_eq!(opening(1, 1), "Review 1 snapshot");
    assert_eq!(opening(1, 3), "Review 1 of 3 snapshots");
    assert_eq!(opening(2, 2), "Review 2 of 2 snapshots");
}

#[test]
fn the_approved_line_agrees_with_its_count() {
    assert_eq!(
        approved_line(1),
        "Approved 1 snapshot: its reference is updated and staged. Commit it with your change."
    );
    assert_eq!(
        approved_line(2),
        "Approved 2 snapshots: their references are updated and staged. Commit them with your change."
    );
}
