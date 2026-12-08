use laravel::db::Json;
use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `reviews`.
#[model(table = "reviews")]
pub struct Review {
    pub id: i64,
    pub build_id: i64,
    pub user_id: Option<i64>,
    pub action: String,
    #[default]
    pub snapshot_ids: Json<Vec<i64>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub client_name: Option<String>,
    pub agent: Option<String>,
    #[default]
    pub source: String,
    pub token_name: Option<String>,
    pub note: Option<String>,
    /// The agent named itself (`agent` on the tool): it comes first in [`crate::domain::reviews::by`].
    #[default]
    pub agent_named: bool,
}
