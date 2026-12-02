use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `pr_comments`.
#[model(table = "pr_comments")]
pub struct PrComment {
    pub id: i64,
    pub project_id: i64,
    pub pr_number: i32,
    pub forge_comment_id: String,
    pub body_sha256: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
