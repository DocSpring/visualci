use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `admin_audit`.
#[model(table = "admin_audit")]
pub struct AdminAudit {
    pub id: i64,
    pub user_id: Option<i64>,
    pub client: Option<String>,
    pub agent: Option<String>,
    pub tool: String,
    #[default]
    pub arguments: serde_json::Value,
    pub reason: Option<String>,
    pub ok: bool,
    pub created_at: Timestamp,
}
