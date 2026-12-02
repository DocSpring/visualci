use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A build's own snapshot row.
#[model]
pub struct Snapshot {
    pub id: i64,
    pub pid: Uuid,
    pub build_id: i64,
    #[default]
    pub group_key: String,
    pub name: String,
    #[default]
    pub platform: String,
    pub kind: String,
    pub source_fingerprint: String,
    pub source_blob: Option<String>,
    #[default]
    pub state: String,
    pub base_snapshot_id: Option<i64>,
    pub review: Option<String>,
    #[default]
    pub carried_forward: bool,
    #[default]
    pub sourced: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
