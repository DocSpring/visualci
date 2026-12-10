//! The commands that work with no VisualCI service: `visualci render` (a PDF's pages on this machine) and `visualci
//! verify`, `visualci review` and `visualci report` (Local VisualCI: checking, approving and sharing against references
//! committed to the repository, sc-12046).

pub mod render;
pub mod report;
pub mod review;
pub(crate) mod review_api;
mod review_guard;
pub mod verify;
