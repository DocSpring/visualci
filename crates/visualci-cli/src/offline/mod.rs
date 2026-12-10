//! The commands that work with no VisualCI service: `visualci render` (a PDF's pages on this machine) and `visualci
//! verify` (Local VisualCI's check against references committed to the repository, sc-12046).

pub mod render;
pub mod verify;
