//! Storage: content-addressed blobs and page texts.

pub mod blobs;
pub mod errors;
pub mod retry;
pub mod texts;

pub use blobs::BlobStore;
