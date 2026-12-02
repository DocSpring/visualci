use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `branch_checks`.
///
/// Its key is (project_id, branch). Models can't have composite keys yet (laravel/rust-framework#499), so `project_id`
/// stands as the key: query it by both columns, never `find` it.
#[model(table = "branch_checks")]
pub struct BranchCheck {
    #[key]
    pub project_id: i64,
    pub branch: String,
    #[default]
    pub checked_at: Timestamp,
}
