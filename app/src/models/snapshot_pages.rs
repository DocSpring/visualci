use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `snapshot_pages`.
#[model(table = "snapshot_pages")]
pub struct SnapshotPage {
    pub id: i64,
    pub snapshot_id: i64,
    pub position: i32,
    pub op: String,
    pub state: String,
    pub head_index: Option<i32>,
    pub base_index: Option<i32>,
    pub head_image: Option<String>,
    pub base_image: Option<String>,
    pub head_text_sha: Option<String>,
    pub base_text_sha: Option<String>,
    pub diff_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
