use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A row of `comment_threads`.
#[model(table = "comment_threads")]
pub struct CommentThread {
    pub id: i64,
    pub pid: Uuid,
    pub project_id: i64,
    pub branch: String,
    pub snapshot_name: String,
    #[default]
    pub platform: String,
    pub page: Option<i32>,
    #[default]
    pub side: String,
    #[default]
    pub anchor: serde_json::Value,
    pub build_id: Option<i64>,
    pub resolved_at: Option<Timestamp>,
    pub resolved_by: Option<i64>,
    /// The agent that resolved it, when one named itself.
    #[default]
    pub resolved_agent: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
