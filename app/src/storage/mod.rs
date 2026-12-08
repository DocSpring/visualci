//! Storage: content-addressed blobs and page texts.

pub mod blobs;
pub mod errors;
pub mod multipart;
mod objects;
pub mod retry;
pub mod texts;

pub use blobs::BlobStore;
