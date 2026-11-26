//! VisualCI's core: content fingerprints for PDFs and images, image diffs, and page alignment for documents.
//!
//! The same code runs in the CLI (to skip uploads) and on the server (to skip renders), so a fingerprint computed on a
//! laptop matches the one the server computes.

pub mod align;
pub mod diff;
pub mod image_hash;
pub mod pdf;
pub mod text;

/// Hex SHA-256 of some bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}
