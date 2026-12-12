//! A project's settings as the web app shows them and the MCP server returns them (`projects::Settings`).

use visualci_core::config::ScopedIgnoreRule;

use crate::models::Project;

/// A project's settings, as the web app shows them and the MCP server returns them.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Settings {
    pub slug: String,
    pub name: String,
    /// The forge the repository is on (`github`), and the repository's URL.
    pub forge: Option<String>,
    pub repository_url: Option<String>,
    /// Whether the forge's app is installed on the repository, so pull requests get VisualCI's check and people's
    /// access follows their permission on it.
    pub forge_app_installed: bool,
    /// The GitLab project it was added for, while VisualCI's bot waits to be invited to it (`forge::gitlab_add`).
    /// Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gitlab_pending_url: Option<String>,
    /// The username of VisualCI's GitLab bot to invite, while it's waited for (`visualci` on gitlab.com, a
    /// self-managed GitLab's own otherwise). Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gitlab_bot: Option<String>,
    /// When the project's own GitLab access token expires (`2027-12-01`), for a project linked with one; its members
    /// see only this, never the token. Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forge_token_expires_on: Option<String>,
    /// When the forge's webhook last delivered a verified event, or VisualCI added it (GitLab).
    pub forge_webhook_at: Option<String>,
    /// Whether the screenshots visualci.yml's `gallery` names are public.
    pub gallery_enabled: bool,
    /// Whether project tokens may approve changes over MCP; off keeps approving with people.
    pub tokens_can_approve: bool,
    /// Who reviews (approves, rejects, accepts variants, ignores changes): `except` (every member with Write, except
    /// `cant_approve`) or `only` (`approvers`). The lists apply to organization admins too.
    pub approvers_mode: String,
    /// People who can't review in this project, by login: they read and comment (`except` mode).
    pub cant_approve: Vec<String>,
    /// The project's approvers, by login, and GitHub teams as `@org/team` (`only` mode).
    pub approvers: Vec<String>,
    /// Whether VisualCI comments on a pull request whose builds are all unchanged. Off by default: the VisualCI check
    /// still passes, and a comment already there (an earlier build had changes) keeps being updated.
    pub comment_when_unchanged: bool,
    /// How many minutes a CI build may go without an upload before VisualCI closes it as timed out (its CI job most
    /// likely died before `visualci build finalize`).
    pub receive_timeout_minutes: i32,
    /// Whether anyone, signed in or not, can read the project's builds and diffs (open source). Settings, tokens and
    /// reviewing stay with its members.
    pub public: bool,
    /// The forge says the linked repository is public (checked on linking and once a day). Only then can the project
    /// be public.
    pub repository_public: bool,
    /// The forge verified the repository as public with an OSI-approved licence (checked on linking and once a day).
    pub open_source: bool,
    /// Why it isn't open source, or its licence when it is.
    pub open_source_note: Option<String>,
    /// Whether its builds draw from the open source pool now: open source, public, and not withdrawn by staff.
    pub open_source_pool: bool,
    pub open_source_withdrawn: bool,
    /// Why VisualCI staff count it as open source when its licence file can't be read word for word, if they do.
    pub open_source_granted: Option<String>,
    /// A change VisualCI made on its own (made private when its repository went private), until it's dismissed.
    pub notice: Option<String>,
    /// Why a sync unlinked it, with the fix (the bot or app can't reach the repository, or its linker doesn't maintain
    /// it), until it's linked again, for its members. Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_lost: Option<String>,
    /// The link that fixes it, when it's one click away (`forge::link_lost::fix`). Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link_lost_fix: Option<crate::forge::link_lost::Fix>,
    pub default_branch: String,
    pub ci_mode: String,
    pub renderer: String,
    pub dpi: i32,
    /// `None`: the default for each snapshot's kind (0.05 for a screenshot, exact for a PDF).
    pub threshold: Option<f64>,
    /// How much of a page may change and still count as within tolerance (`200px`, `0.5%`); `None` is off.
    pub max_changed: Option<String>,
    /// `None`: the default for each snapshot's kind (ignored for a screenshot, counted for a PDF).
    pub ignore_anti_aliasing: Option<bool>,
    pub ignore_rules: Vec<ScopedIgnoreRule>,
    /// The project's webhook (`project_webhooks::settings`), for its members; `null` with none.
    pub webhook: serde_json::Value,
    /// Whether the people who can approve hear of a build whose changes have waited 15 minutes for a review, by email
    /// and in Slack (`notify::review_reminders`).
    pub review_reminders: bool,
    /// The Slack incoming webhook review reminders post to (`slack::settings`: the URL's last four characters, never
    /// the URL, and the last post), for its members; `null` with none.
    pub slack_webhook: serde_json::Value,
}

impl From<&Project> for Settings {
    fn from(p: &Project) -> Self {
        Self {
            slug: p.slug.clone(),
            name: p.name.clone(),
            forge: p.forge.clone(),
            repository_url: p.repository_url.clone(),
            forge_app_installed: p.forge_installation.is_some(),
            gitlab_pending_url: None,
            gitlab_bot: None,
            forge_token_expires_on: None,
            forge_webhook_at: p.forge_webhook_at.map(|d| d.to_string()),
            gallery_enabled: p.gallery_enabled,
            tokens_can_approve: p.tokens_can_approve,
            approvers_mode: p.approvers_mode.clone(),
            cant_approve: Vec::new(),
            approvers: Vec::new(),
            comment_when_unchanged: p.comment_when_unchanged,
            receive_timeout_minutes: p.receive_timeout_minutes,
            public: p.public,
            repository_public: p.repository_public,
            open_source: p.open_source,
            open_source_note: p.open_source_note.clone(),
            open_source_pool: super::credits::counts_as_open_source(p),
            open_source_withdrawn: p.open_source_withdrawn,
            open_source_granted: p.open_source_granted_reason.clone(),
            notice: p.notice.clone(),
            link_lost: None,
            link_lost_fix: None,
            default_branch: p.default_branch.clone(),
            ci_mode: p.ci_mode.clone(),
            renderer: p.renderer.clone(),
            dpi: p.dpi,
            threshold: p.threshold,
            max_changed: p.max_changed.clone(),
            ignore_anti_aliasing: p.ignore_anti_aliasing,
            ignore_rules: super::projects::ignore_rules(p),
            webhook: serde_json::Value::Null,
            review_reminders: p.review_reminders,
            slack_webhook: serde_json::Value::Null,
        }
    }
}

impl Settings {
    /// The project's settings with its approver lists.
    ///
    /// # Errors
    /// On a database error.
    pub async fn of(p: &Project) -> laravel::Result<Self> {
        Self::shown_to(p, true).await
    }

    /// The settings as someone sees them: a public project's approver lists are its members' business, so anyone
    /// else gets them empty.
    pub async fn shown_to(p: &Project, member: bool) -> laravel::Result<Self> {
        if !member {
            return Ok(Self::from(p));
        }
        let rules = super::approvers::rules(p).await?;
        let names = |v: Vec<super::approvers::Entry>| v.into_iter().map(|e| e.name).collect();
        let webhook = super::project_webhooks::settings(p).await?;
        let slack_webhook = super::slack::settings(p).await?;
        let gitlab_pending_url = crate::forge::gitlab_add::pending_url(p.id).await?;
        let id = p.id;
        let expires: Option<String> =
            laravel::db::query!("SELECT COALESCE(forge_token_expires_on::text, '') FROM projects WHERE id = {id}")
                .scalar()
                .await?;
        let forge_token_expires_on = expires.filter(|d| !d.is_empty());
        let gitlab_bot = gitlab_pending_url
            .as_ref()
            .and_then(|_| laravel::config().get::<crate::config::Gitlab>().map(|g| g.bot_username.clone()));
        Ok(Self {
            forge_token_expires_on,
            cant_approve: names(rules.blocked),
            approvers: names(rules.approvers),
            webhook,
            slack_webhook,
            gitlab_pending_url,
            gitlab_bot,
            link_lost: p.link_lost.clone(),
            link_lost_fix: crate::forge::link_lost::fix(p).await?,
            ..Self::from(p)
        })
    }
}
