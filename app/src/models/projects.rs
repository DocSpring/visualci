use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

/// A row of `projects`.
#[model(table = "projects")]
pub struct Project {
    pub id: i64,
    pub pid: Uuid,
    pub organization_id: i64,
    pub slug: String,
    pub name: String,
    #[default]
    pub default_branch: String,
    #[default]
    pub ci_mode: String,
    #[default]
    pub renderer: String,
    #[default]
    pub dpi: i32,
    #[default]
    pub threshold: f64,
    #[default]
    pub ignore_anti_aliasing: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[default]
    pub ignore_rules: serde_json::Value,
    pub forge: Option<String>,
    pub repository_url: Option<String>,
    pub forge_installation: Option<String>,
    #[default]
    pub gallery_enabled: bool,
    #[default]
    pub public: bool,
    pub forge_webhook_at: Option<Timestamp>,
    /// A self-managed GitLab project's access token, encrypted (`secrets`): never serialized.
    #[serde(skip)]
    pub forge_token_enc: Option<String>,
    #[default]
    pub repository_public: bool,
    pub repository_checked_at: Option<Timestamp>,
    #[default]
    pub open_source: bool,
    pub open_source_note: Option<String>,
    #[default]
    pub open_source_withdrawn: bool,
    pub notice: Option<String>,
    pub linked_by: Option<i64>,
    #[default]
    pub tokens_can_approve: bool,
    /// Whether VisualCI comments on a pull request whose builds are all unchanged (off by default).
    #[default]
    pub comment_when_unchanged: bool,
    pub repository_id: Option<String>,
    /// The gallery URLs last purged as published (`jobs::purge_gallery`).
    #[default]
    pub gallery_urls: serde_json::Value,
}

impl crate::auth::InProject for Project {
    fn project_id(&self) -> i64 {
        self.id
    }
    fn organization_id(&self) -> i64 {
        self.organization_id
    }
}
