use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `build_groups`.
///
/// Its key is (build_id, key). Models can't have composite keys yet (laravel/rust-framework#499), so `build_id`
/// stands as the key: query it by both columns, never `find` it.
#[model(table = "build_groups")]
pub struct BuildGroup {
    #[key]
    pub build_id: i64,
    pub key: String,
    pub hash: String,
    pub snapshot_count: i32,
    pub matched: Option<bool>,
    pub source_build_id: Option<i64>,
    pub shard: Option<i32>,
    /// A group a subset build read from an earlier build because it ran none of its jobs (`groups::record_sources`).
    pub skipped: bool,
    pub created_at: Timestamp,
}
