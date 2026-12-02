use laravel::model::model;
use laravel::time::Timestamp;

/// Page text, stored once by its SHA-256.
#[model]
pub struct Text {
    #[key]
    pub sha256: String,
    pub body: String,
    #[default]
    pub created_at: Timestamp,
}
