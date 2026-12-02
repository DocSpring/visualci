use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// Every snapshot of a build, its own and those read from the build a group is sourced from: a read-only model over
/// the `effective_snapshots` view. `id` isn't unique here (a held row appears under every build that reads it).
#[model(table = "effective_snapshots")]
pub struct EffectiveSnapshot {
    pub id: i64,
    pub pid: Uuid,
    pub build_id: i64,
    pub group_key: String,
    pub name: String,
    pub platform: String,
    pub kind: String,
    pub source_fingerprint: String,
    pub source_blob: Option<String>,
    pub state: String,
    pub base_snapshot_id: Option<i64>,
    pub review: Option<String>,
    pub carried_forward: bool,
    pub sourced: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
