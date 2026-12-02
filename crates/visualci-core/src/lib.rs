//! VisualCI's core: content fingerprints for PDFs and images, image diffs, page alignment for documents, and
//! normalized diffs for text snapshots (plain text, JSON, HTML) with parsers for test frameworks' snapshot files.
//!
//! The same code runs in the CLI (to skip uploads) and on the server (to skip renders), so a fingerprint computed on a
//! laptop matches the one the server computes, and a diff made locally with [`diff::diff`] (`vci-diff-1`) counts the
//! same pixels as the server's.
//!
//! Features, both on by default: `pdf` (PDF fingerprints and pages, with lopdf) and `config` (visualci.yml, with
//! globset and schemars). With `default-features = false` the crate is the image diff, image fingerprints, page
//! alignment and text snapshot diffs.

pub mod adapters;
pub mod align;
#[cfg(feature = "config")]
pub mod config;
pub mod diff;
pub mod image_hash;
#[cfg(feature = "pdf")]
pub mod pdf;
pub mod snapshot_text;
pub mod text;

/// Hex SHA-256 of some bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}
