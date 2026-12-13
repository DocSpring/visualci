//! VisualCI's core: content fingerprints for PDFs and images, image diffs, page alignment for documents, and
//! normalized diffs for text snapshots (plain text, JSON, HTML) with parsers for test frameworks' snapshot files.
//!
//! The same code runs in the CLI (to skip uploads) and on the server (to skip renders), so a fingerprint computed on a
//! laptop matches the one the server computes.

pub mod adapters;
pub mod align;
pub mod anti_aliasing;
#[cfg(feature = "bundle")]
pub mod bundle;
pub mod config;
pub mod config_keys;
pub mod derived;
pub mod diff;
pub mod faint;
pub mod gallery_entries;
pub mod image_hash;
pub mod image_preview;
pub mod local;
pub mod manifest;
pub mod moves;
mod moves_subpixel;
pub mod office;
mod overlay_png;
pub mod page_selection;
pub mod pdf;
pub mod pdf_budget;
pub mod pdf_text;
pub mod render_args;
pub mod snapshot_name;
/// Text snapshots: the `snapshot-diff` crate.
pub mod snapshot_text {
    pub use snapshot_diff::*;
}
pub mod text;
pub mod tolerance;
pub mod unstable_cause;

/// Hex SHA-256 of some bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// "1,000,000": a whole number with a comma between each group of three digits.
#[must_use]
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}
