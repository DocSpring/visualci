use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `baselines`.
#[model(table = "baselines")]
pub struct Baseline {
    pub id: i64,
    pub project_id: i64,
    pub build_name: String,
    pub name: String,
    #[default]
    pub platform: String,
    #[default]
    pub environment: String,
    pub branch: String,
    pub commit_sha: String,
    pub build_id: i64,
    pub snapshot_id: Option<i64>,
    pub approved_by: Option<i64>,
    pub approval: String,
    pub created_at: Timestamp,
    #[default]
    pub mode: String,
    pub review_id: Option<i64>,
    /// For an `inherited` approval: the base-branch build whose approval settled this build.
    pub inherited_from_build_id: Option<i64>,
}
