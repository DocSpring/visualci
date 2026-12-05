use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A bulk download of a build's images (sc-8869): a tar.zst in the bucket, built by a job.
#[model(table = "downloads")]
pub struct Download {
    pub id: i64,
    pub pid: Uuid,
    pub build_id: i64,
    pub filter: serde_json::Value,
    pub filter_key: String,
    #[default]
    pub state: String,
    pub object_key: Option<String>,
    #[default]
    pub files: i32,
    #[default]
    pub bytes: i64,
    #[default]
    pub summary: serde_json::Value,
    pub error: Option<String>,
    /// While building: the archive's files written so far.
    #[default]
    pub files_done: i32,
    /// While building: the files the archive will hold, once the job has counted them.
    pub files_total: Option<i32>,
    pub ready_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
