use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `renders`.
#[model(table = "renders")]
pub struct Render {
    pub id: i64,
    pub source_fingerprint: String,
    pub renderer: String,
    pub source_blob: String,
    #[default]
    pub state: String,
    #[default]
    pub attempts: i32,
    pub claimed_at: Option<Timestamp>,
    #[default]
    pub pages: serde_json::Value,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub completed_at: Option<Timestamp>,
    pub wait_ms: Option<i64>,
    pub render_ms: Option<i64>,
    pub project_id: Option<i64>,
    pub claim_token_hash: Option<String>,
}
