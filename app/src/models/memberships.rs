use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `memberships`.
#[model(table = "memberships")]
pub struct Membership {
    pub id: i64,
    pub organization_id: i64,
    pub user_id: i64,
    #[default]
    pub role: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub source: String,
    pub synced_at: Option<Timestamp>,
}
