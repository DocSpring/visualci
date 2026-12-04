use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A client's bundle of new files for a build (sc-8868 part 3): declared, uploaded to one presigned URL, then unpacked
/// and checked by a job (`domain::bundles`).
#[model(table = "bundle_uploads")]
pub struct BundleUpload {
    pub id: i64,
    pub pid: Uuid,
    pub build_id: i64,
    pub object_key: String,
    /// What the client declared: `[{"sha256": …, "size": …}]`.
    pub entries: serde_json::Value,
    pub files: i32,
    pub compressed_bytes: i64,
    pub unpacked_bytes: i64,
    #[default]
    pub state: String,
    pub error: Option<String>,
    /// Unpackings the store stopped part-way (`bundles::MAX_ATTEMPTS`).
    #[default]
    pub attempts: i32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
