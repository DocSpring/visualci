use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `ignored_changes`.
#[model(table = "ignored_changes")]
pub struct IgnoredChange {
    pub id: i64,
    pub project_id: i64,
    pub name: String,
    #[default]
    pub platform: String,
    pub fingerprint: String,
    /// The page it was made on (0 for an image): only that page's changes match it.
    pub page_index: i32,
    /// The diff it was made from: its areas and image, for the project's settings and the build page.
    pub diff_id: Option<i64>,
    /// The build and snapshot it was made on, for a link to that page (sc-11457); none on rows from before.
    pub build_id: Option<i64>,
    pub snapshot_id: Option<i64>,
    pub created_by: Option<i64>,
    /// The agent that ignored it, when one named itself.
    pub created_agent: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
