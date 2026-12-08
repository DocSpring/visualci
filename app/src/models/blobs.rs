use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `blobs`.
#[model(table = "blobs")]
pub struct Blob {
    #[key]
    pub sha256: String,
    pub size: i64,
    pub content_type: String,
    pub uploaded_at: Option<Timestamp>,
    pub pixel_fingerprint: Option<String>,
    /// A PDF's fingerprint, reported by the renderer that drew it (`visualci_core::pdf`).
    pub pdf_fingerprint: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    /// An image's average colour (`#rrggbb`) and ThumbHash (base64), for what shows before it loads; both empty when
    /// it couldn't be read (`domain::blobs`).
    pub color: Option<String>,
    pub thumbhash: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Marked by retention before it deletes the object; registering the hash again clears it.
    #[default]
    pub deleting: bool,
}
