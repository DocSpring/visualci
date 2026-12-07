//! VisualCI's core: content fingerprints for PDFs and images, image diffs, page alignment for documents, and
//! normalized diffs for text snapshots (plain text, JSON, HTML) with parsers for test frameworks' snapshot files.
//!
//! The same code runs in the CLI (to skip uploads) and on the server (to skip renders), so a fingerprint computed on a
//! laptop matches the one the server computes.

pub mod adapters;
pub mod align;
#[cfg(feature = "bundle")]
pub mod bundle;
pub mod config;
pub mod diff;
pub mod image_hash;
pub mod manifest;
mod overlay_png;
pub mod pdf;
pub mod snapshot_name;
/// Text snapshots: the `snapshot-diff` crate.
pub mod snapshot_text {
    pub use snapshot_diff::*;
}
pub mod text;

/// Hex SHA-256 of some bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}
