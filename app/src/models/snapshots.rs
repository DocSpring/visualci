use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A build's own snapshot row. To read a build's snapshots, use [`EffectiveSnapshot`](super::EffectiveSnapshot),
/// which includes the groups the build reads from an earlier build.
#[model(table = "snapshots")]
pub struct Snapshot {
    pub id: i64,
    #[default]
    pub group_key: String,
    pub pid: Uuid,
    pub build_id: i64,
    pub name: String,
    #[default]
    pub platform: String,
    pub kind: String,
    pub source_fingerprint: String,
    pub source_blob: Option<String>,
    pub render_id: Option<i64>,
    pub engine: Option<String>,
    pub threshold: Option<f64>,
    pub ignore_anti_aliasing: Option<bool>,
    #[default]
    pub meta: serde_json::Value,
    #[default]
    pub state: String,
    pub base_snapshot_id: Option<i64>,
    pub review: Option<String>,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[default]
    pub carried_forward: bool,
    pub format: Option<String>,
    #[default]
    pub ignore_rules: serde_json::Value,
    #[default]
    pub environment: String,
    pub matched_environment: Option<String>,
    pub baseline_id: Option<i64>,
    pub matches_build_id: Option<i64>,
    #[default]
    pub sourced: bool,
    /// Its content differed between runs at the same commit: `runs` (the CLI's runs) or `rerun` (another build), null
    /// when not known to (`crate::domain::unstable`).
    pub unstable: Option<String>,
    /// What likely made an unstable snapshot's captures differ, from their pixels (`visualci_core::unstable_cause`);
    /// null when they don't say clearly.
    pub unstable_cause: Option<String>,
}

/// Every snapshot of a build, its own and those read from the build a group is sourced from (`effective_snapshots`,
/// docs/design-storage.md). Read-only: `id` isn't unique here, since a held row appears under every build that reads
/// it. A sourced row is unchanged, compared with itself, and never reviewed.
#[model(table = "effective_snapshots")]
pub struct EffectiveSnapshot {
    pub id: i64,
    pub group_key: String,
    pub pid: Uuid,
    pub build_id: i64,
    pub name: String,
    pub platform: String,
    pub kind: String,
    pub source_fingerprint: String,
    pub source_blob: Option<String>,
    pub render_id: Option<i64>,
    pub engine: Option<String>,
    pub threshold: Option<f64>,
    pub ignore_anti_aliasing: Option<bool>,
    pub meta: serde_json::Value,
    pub state: String,
    pub base_snapshot_id: Option<i64>,
    pub review: Option<String>,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub carried_forward: bool,
    pub format: Option<String>,
    pub ignore_rules: serde_json::Value,
    pub environment: String,
    pub matched_environment: Option<String>,
    pub baseline_id: Option<i64>,
    pub matches_build_id: Option<i64>,
    pub sourced: bool,
    pub unstable: Option<String>,
    pub unstable_cause: Option<String>,
}
