use laravel::model::model;
use laravel::time::Timestamp;

/// A row of `renders`.
#[model(table = "renders")]
pub struct Render {
    pub id: i64,
    pub source_fingerprint: String,
    pub renderer: String,
    pub source_blob: String,
    #[default]
    pub state: String,
    #[default]
    pub attempts: i32,
    pub claimed_at: Option<Timestamp>,
    #[default]
    pub pages: serde_json::Value,
    pub error: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub completed_at: Option<Timestamp>,
    pub wait_ms: Option<i64>,
    pub render_ms: Option<i64>,
    pub project_id: Option<i64>,
    pub claim_token_hash: Option<String>,
    /// The PNGs this render's claims uploaded through its own uploads: the only page images completing it may name.
    #[default]
    pub uploads: serde_json::Value,
    /// When a snapshot last reused it (retention leaves its images and texts alone for a day after).
    pub used_at: Option<Timestamp>,
    /// What the renderer drew differently from the PDF as written, one warning a line (a form field drawn with a
    /// fallback appearance); `None` for a render without any.
    pub warning: Option<String>,
    /// A base's PDF drawn again only because VisualCI's renderer version changed: its pages aren't charged.
    #[default]
    pub renderer_update: bool,
}
