//! The commands that work with no VisualCI service: `visualci render` (a PDF's pages on this machine) and `visualci
//! init`, `visualci verify`, `visualci review`, `visualci report` and `visualci comment` (Local VisualCI: finding,
//! checking, approving and sharing against references committed to the repository, sc-12046).

pub mod comment;
pub mod init;
pub mod mcp;
pub mod render;
pub mod report;
pub mod review;
pub(crate) mod review_api;
pub(crate) mod review_fetched;
mod review_guard;
pub(crate) mod review_ops;
pub mod verify;
