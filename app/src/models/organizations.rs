use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A row of `organizations`.
#[model(table = "organizations")]
pub struct Organization {
    pub id: i64,
    pub pid: Uuid,
    pub slug: String,
    pub name: String,
    #[default]
    pub credits_balance: i64,
    pub stripe_customer_id: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[default]
    pub plan: String,
    pub stripe_subscription_id: Option<String>,
    #[default]
    pub auto_reload_packs: i32,
    pub reload_started_at: Option<Timestamp>,
    pub billing_problem: Option<String>,
    pub reloads_paused_at: Option<Timestamp>,
    pub setup_dismissed_at: Option<Timestamp>,
    pub billing_email: Option<String>,
    pub stripe_event_at: Option<Timestamp>,
}
