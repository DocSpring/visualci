use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A row of `feedback`.
#[model(table = "feedback")]
pub struct Feedback {
    pub id: i64,
    pub pid: Uuid,
    pub user_id: Option<i64>,
    pub project_id: Option<i64>,
    pub account: String,
    pub title: String,
    pub kind: String,
    pub description: String,
    pub impact: Option<String>,
    pub task: Option<String>,
    #[default]
    pub request_ids: serde_json::Value,
    pub tool: Option<String>,
    pub error: Option<String>,
    pub suggestion: Option<String>,
    pub category: Option<String>,
    #[default]
    pub source: String,
    pub session: Option<String>,
    pub agent: Option<serde_json::Value>,
    pub idempotency_key: Option<String>,
    pub channel: String,
    pub client: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub notified_at: Option<Timestamp>,
    pub handled_at: Option<Timestamp>,
    pub handled_by: Option<i64>,
    pub handled_note: Option<String>,
}
