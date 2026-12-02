use laravel::model::model;
use laravel::time::Timestamp;

/// A build's group. The table's key is (build_id, key): models can't have composite keys yet
/// (laravel/rust-framework#499), so `build_id` stands as the key and the model is only queried, never found by key.
#[model]
pub struct BuildGroup {
    #[key]
    pub build_id: i64,
    pub key: String,
    pub hash: String,
    pub snapshot_count: i32,
    pub matched: Option<bool>,
    pub source_build_id: Option<i64>,
    pub created_at: Timestamp,
}
