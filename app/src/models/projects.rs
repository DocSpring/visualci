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
    /// The diff threshold; `None` uses the default for each snapshot's kind (`domain::projects::diff_options`).
    pub threshold: Option<f64>,
    /// Whether anti-aliasing is skipped; `None` uses the default for each snapshot's kind.
    pub ignore_anti_aliasing: Option<bool>,
    /// How much of a page may change and still count as within tolerance (`200px`, `0.5%`); `None` is off.
    pub max_changed: Option<String>,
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
    pub forge_token_enc: Option<String>,
    /// Where the project's events are posted (`domain::project_webhooks`), and the secret that signs them, encrypted.
    pub webhook_url: Option<String>,
    pub webhook_secret_enc: Option<String>,
    /// Whether the people who can approve hear of a build that has waited 15 minutes for review, by email and in
    /// Slack (`notify::review_reminders`; on by default).
    #[default]
    pub review_reminders: bool,
    /// The project's Slack incoming webhook URL for those reminders, encrypted (the URL alone posts to the channel).
    pub slack_webhook_enc: Option<String>,
    #[default]
    pub repository_public: bool,
    pub repository_checked_at: Option<Timestamp>,
    #[default]
    pub open_source: bool,
    pub open_source_note: Option<String>,
    #[default]
    pub open_source_withdrawn: bool,
    /// A staff grant's reason (`forge::open_source_grant`); who gave it and when are columns read only by audits.
    pub open_source_granted_reason: Option<String>,
    pub notice: Option<String>,
    /// Why a sync unlinked it, with the fix (`forge::link_lost::unlink_lost`), until it's linked again.
    pub link_lost: Option<String>,
    /// What `link_lost` is about (`forge::link_lost::Lost::as_str`, or `token`), which picks the fix's link.
    pub link_lost_reason: Option<String>,
    pub linked_by: Option<i64>,
    /// Whether a project token may approve, accept a variant or ignore a change (off by default: tokens upload).
    #[default]
    pub tokens_can_approve: bool,
    /// Who reviews: `except` (every member with Write, minus the "can't approve" list) or `only` (the approvers;
    /// `domain::approvers`).
    #[default]
    pub approvers_mode: String,
    /// Whether VisualCI comments on a pull request whose builds are all unchanged (off by default).
    #[default]
    pub comment_when_unchanged: bool,
    /// How many minutes a CI build may go without an upload before it's closed as timed out (10 to 360, 60 by
    /// default; `domain::processing::expire_abandoned`).
    #[default]
    pub receive_timeout_minutes: i32,
    pub repository_id: Option<String>,
    /// The gallery URLs last purged as published (`jobs::purge_gallery`).
    #[default]
    pub gallery_urls: serde_json::Value,
    /// When an admin deleted it (`domain::project_deletion`): hidden everywhere at once, purged 7 days later.
    pub deleted_at: Option<Timestamp>,
    pub deleted_by: Option<i64>,
}

impl Project {
    /// Projects nobody has deleted: every lookup for people, tokens, uploads and webhooks starts here.
    pub fn live() -> laravel::db::Builder<Self> {
        Self::query().filter(Self::deleted_at.is_null())
    }

    /// A project nobody has deleted, by id.
    ///
    /// # Errors
    /// On a database error.
    pub async fn find_live(id: i64) -> laravel::Result<Option<Self>> {
        Self::live().filter(Self::id.eq(id)).first().await
    }
}

impl crate::auth::InProject for Project {
    fn project_id(&self) -> i64 {
        self.id
    }
    fn organization_id(&self) -> i64 {
        self.organization_id
    }
}
