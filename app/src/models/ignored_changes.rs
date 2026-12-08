use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `ignored_changes`.
#[model(table = "ignored_changes")]
pub struct IgnoredChange {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    #[default]
    pub platform: String,
    pub fingerprint: String,
    pub created_by: Option<i64>,
    /// The agent that ignored it, when one named itself.
    pub created_agent: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
