use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use super::Organization;

#[model]
pub struct Project {
    pub id: i64,
    pub pid: Uuid,
    pub organization_id: i64,
    pub slug: String,
    pub name: String,
    #[default]
    pub default_branch: String,
    #[default]
    pub ignore_rules: serde_json::Value,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub organization: BelongsTo<Organization>,
}
