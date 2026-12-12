use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `diffs`.
#[model(table = "diffs")]
pub struct Diff {
    pub id: i64,
    pub base_image: String,
    pub head_image: String,
    pub options_key: String,
    pub changed_pixels: i64,
    pub changed_fraction: f64,
    pub size_changed: bool,
    pub fingerprint: Option<String>,
    pub result: serde_json::Value,
    pub overlay_blob: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// When a comparison last reused it (retention leaves its overlay alone for a day after).
    pub used_at: Option<Timestamp>,
    /// Its images for the pull request comment, made on first use: `{"shas": [boxed, before, after], "moved": bool}`
    /// (`forge::pr_comment`).
    pub comment_images: Option<serde_json::Value>,
    /// Its change by content, for grouping a build's same changes (`domain::change_groups`): empty when it can't have
    /// one, null until worked out.
    pub change_key: Option<String>,
}
