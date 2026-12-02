use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A row of `comments`.
#[model(table = "comments")]
pub struct Comment {
    pub id: i64,
    pub pid: Uuid,
    pub thread_id: i64,
    pub user_id: Option<i64>,
    pub author_kind: String,
    pub agent: Option<String>,
    pub body: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
