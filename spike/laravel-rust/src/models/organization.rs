use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model]
pub struct Organization {
    pub id: i64,
    pub pid: Uuid,
    pub slug: String,
    pub name: String,
    #[default]
    pub credits_balance: i64,
    #[default]
    pub plan: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
