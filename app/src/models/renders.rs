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
    /// The pages and document fingerprint the renderer reported, while the render is `verifying` (its page images
    /// being checked by `jobs::finish_render`).
    pub report: Option<serde_json::Value>,
    /// When the report was accepted (it went `verifying`).
    pub reported_at: Option<Timestamp>,
    /// When the sweep last queued its check again.
    pub verify_checked_at: Option<Timestamp>,
    /// Until when a `renders.finish` run holds it.
    pub finishing_until: Option<Timestamp>,
    /// What the renderer drew differently from the PDF as written, one warning a line (a form field drawn with a
    /// fallback appearance); `None` for a render without any.
    pub warning: Option<String>,
    /// A base's PDF drawn again only because VisualCI's renderer version changed: its pages aren't charged.
    #[default]
    pub renderer_update: bool,
    /// An encrypted PDF's structure (`visualci_core::pdf::Structure`): what the snapshot page says changed (sc-10569).
    pub structure: Option<serde_json::Value>,
    /// A failed render's fault: `input` (`domain::renders::INPUT_FAULT`) when the PDF itself can't be read or drawn,
    /// `None` when the renderer failed.
    pub fault: Option<String>,
}
