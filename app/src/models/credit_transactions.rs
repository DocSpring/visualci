use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `credit_transactions`.
#[model(table = "credit_transactions")]
pub struct CreditTransaction {
    pub id: i64,
    pub organization_id: i64,
    pub amount: i64,
    pub balance_after: i64,
    pub kind: String,
    pub reference: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub project_id: Option<i64>,
    #[default]
    pub open_source_credits: i64,
    pub build_id: Option<i64>,
    pub day: Option<laravel::time::civil::Date>,
}
