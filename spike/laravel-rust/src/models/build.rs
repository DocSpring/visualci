use laravel::db::Json;
use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use super::Project;

/// `parent_commits` is JSON: Laravel Rust models have no Postgres array type.
#[model]
pub struct Build {
    pub id: i64,
    pub pid: Uuid,
    pub project_id: i64,
    pub number: i32,
    #[default]
    pub name: String,
    pub commit_sha: String,
    pub branch: String,
    pub pr_number: Option<i32>,
    #[default]
    pub parent_commits: Json<Vec<String>>,
    #[default]
    pub mode: String,
    #[default]
    pub state: String,
    #[default]
    pub review_state: String,
    pub conclusion: Option<String>,
    pub base_build_id: Option<i64>,
    #[default]
    pub stats: serde_json::Value,
    pub group_depth: Option<i32>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub completed_at: Option<Timestamp>,

    #[belongs_to]
    pub project: BelongsTo<Project>,
}
