//! Projects: making one, its settings (as the MCP tools and the web app read and change them), and what the domain
//! reads from them.

use visualci_core::config::ScopedIgnoreRule;

use crate::models::Project;

/// The project's default ignore rules for text snapshots, each scoped to a snapshot glob. A build's `visualci.yml`
/// replaces them when it has `ignore`. A stored rule that no longer reads is skipped on its own.
#[must_use]
pub fn ignore_rules(project: &Project) -> Vec<ScopedIgnoreRule> {
    let serde_json::Value::Array(items) = &project.ignore_rules else { return vec![] };
    items
        .iter()
        .filter_map(|v| {
            serde_json::from_value::<ScopedIgnoreRule>(v.clone())
                .inspect_err(
                    |e| tracing::warn!(project = project.id, rule = %v, error = %e, "skipping a stored ignore rule"),
                )
                .ok()
        })
        .collect()
}

/// Diff options for a snapshot, from its own overrides or the project's defaults.
#[must_use]
pub fn diff_options(
    project: &Project,
    threshold: Option<f64>,
    ignore_anti_aliasing: Option<bool>,
) -> visualci_core::diff::DiffOptions {
    visualci_core::diff::DiffOptions {
        threshold: threshold.unwrap_or(project.threshold),
        ignore_anti_aliasing: ignore_anti_aliasing.unwrap_or(project.ignore_anti_aliasing),
    }
}

/// The project's `max_changed`, when it sets one (a stored value that no longer parses counts as none).
#[must_use]
pub fn max_changed(project: &Project) -> Option<visualci_core::tolerance::MaxChanged> {
    project.max_changed.as_deref().and_then(|s| s.parse().ok())
}

/// The render cache key: engine, DPI and renderer version.
#[must_use]
pub fn renderer_key(engine: &str, dpi: i32, renderer_version: &str) -> String {
    format!("{engine}/{dpi}dpi/{renderer_version}")
}

/// What a renderer key's DPI part ends with when the render also reads each page's text with its position, for
/// `pdf_text_patterns` (sc-10701): `pdfbox/140dpi+text/2`.
pub const TEXT_LAYOUT: &str = "+text";

/// A renderer key ([`renderer_key`]) whose render also reads each page's layout ([`TEXT_LAYOUT`]).
#[must_use]
pub fn with_text_layout(key: &str) -> String {
    match key.rsplit_once('/') {
        Some((settings, version)) if !settings.ends_with(TEXT_LAYOUT) => format!("{settings}{TEXT_LAYOUT}/{version}"),
        _ => key.to_string(),
    }
}

/// Whether a renderer key's render reads each page's layout ([`TEXT_LAYOUT`]).
#[must_use]
pub fn has_text_layout(key: &str) -> bool {
    key.rsplit_once('/').is_some_and(|(settings, _)| settings.ends_with(TEXT_LAYOUT))
}

/// Whether two renderer keys ([`renderer_key`]) differ only in VisualCI's renderer version or in reading the pages'
/// layouts ([`TEXT_LAYOUT`]): the same engine and DPI, so the pages look the same.
#[must_use]
pub fn only_version_differs(a: &str, b: &str) -> bool {
    let settings = |k: &str| k.rsplit_once('/').map(|(s, _)| s.trim_end_matches(TEXT_LAYOUT).to_string());
    a != b && settings(a).is_some() && settings(a) == settings(b)
}

/// The organization's own pages under `app.visualci.com/<org>/`, which a project's slug can't take.
pub const RESERVED_SLUGS: &[&str] = &["billing", "repositories", "settings"];

/// Lowercase letters, digits and dashes, at most 60, and not one of the organization's own pages
/// ([`RESERVED_SLUGS`]).
#[must_use]
pub fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 60
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !RESERVED_SLUGS.contains(&s)
}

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
    /// A change VisualCI made on its own (made private when its repository went private), until it's dismissed.
    pub notice: Option<String>,
    pub default_branch: String,
    pub ci_mode: String,
    pub renderer: String,
    pub dpi: i32,
    pub threshold: f64,
    /// How much of a page may change and still count as within tolerance (`200px`, `0.5%`); `None` is off.
    pub max_changed: Option<String>,
    pub ignore_anti_aliasing: bool,
    pub ignore_rules: Vec<ScopedIgnoreRule>,
}

impl From<&Project> for Settings {
    fn from(p: &Project) -> Self {
        Self {
            slug: p.slug.clone(),
            name: p.name.clone(),
            forge: p.forge.clone(),
            repository_url: p.repository_url.clone(),
            forge_app_installed: p.forge_installation.is_some(),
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
            notice: p.notice.clone(),
            default_branch: p.default_branch.clone(),
            ci_mode: p.ci_mode.clone(),
            renderer: p.renderer.clone(),
            dpi: p.dpi,
            threshold: p.threshold,
            max_changed: p.max_changed.clone(),
            ignore_anti_aliasing: p.ignore_anti_aliasing,
            ignore_rules: ignore_rules(p),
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
        Ok(Self { cant_approve: names(rules.blocked), approvers: names(rules.approvers), ..Self::from(p) })
    }
}

/// The receive timeouts a project may have, in minutes (`projects.receive_timeout_minutes`'s check).
pub const RECEIVE_TIMEOUT_MINUTES: std::ops::RangeInclusive<i32> = 10..=360;

/// Changes to a project's settings; fields left out stay as they are.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct SettingsChange {
    /// A new slug, renaming the project (`acme/old` → `acme/new`): lowercase letters, digits and dashes. Its builds,
    /// baselines and tokens stay. The old address and `acme/old` stop working.
    pub slug: Option<String>,
    /// The project's display name.
    pub name: Option<String>,
    /// The repository this project tests, by URL (`https://github.com/acme/web`); an empty string unlinks it.
    /// Linking needs the forge's VisualCI app installed on the repository and you to be an admin or maintainer of
    /// it there. Its pull requests then get VisualCI's check, and people's access to this organization follows their
    /// permission on it. The URL it already links (on GitHub) checks the repository's visibility and licence again,
    /// within a minute.
    pub repository_url: Option<String>,
    /// A project on your organization's own GitLab instance: an access token for it (a project or group access token
    /// with the `api` scope and the Developer role, or Maintainer to let VisualCI add its webhook), sent with
    /// `repository_url`. Stored encrypted; never shown again.
    pub forge_token: Option<String>,
    /// With `repository_url`: a repository belongs to one organization, so when another organization has it linked,
    /// `true` moves the link here (you must maintain the repository; that organization's admins get an email).
    #[serde(default)]
    pub move_link: bool,
    /// `false` takes the public gallery down (visualci.yml's `gallery` decides what's in it); `true` puts it back.
    pub gallery_enabled: Option<bool>,
    /// `true` lets the project's tokens approve, accept variants and ignore changes (CI's agents); `false` (the
    /// default) keeps tokens to uploading, and people approve. Rejecting works either way.
    pub tokens_can_approve: Option<bool>,
    /// Who reviews: `except` (every member with Write except `cant_approve`; the default) or `only` (only
    /// `approvers`). The lists apply to organization admins too; only admins change them.
    pub approvers_mode: Option<String>,
    /// Replaces the people who can't review in this project (by GitHub or GitLab login, admins included). They
    /// read and comment.
    pub cant_approve: Option<Vec<String>>,
    /// Replaces the project's approvers: logins, and GitHub teams as `@org/team`.
    pub approvers: Option<Vec<String>>,
    /// `true`: comment on pull requests even when nothing changed. `false` (the default): a pull request whose builds
    /// are all unchanged gets no comment, only the passing check; a comment already there keeps being updated.
    pub comment_when_unchanged: Option<bool>,
    /// How many minutes a CI build may go without an upload before VisualCI closes it as timed out, 10 to 360 (60 by
    /// default). Raise it for a suite whose jobs go quiet for longer between uploads.
    pub receive_timeout_minutes: Option<i32>,
    /// `true` lets anyone, signed in or not, read the project's builds and diffs (for open source projects);
    /// settings, tokens and reviewing stay with its members. Only a project linked to a public repository can be
    /// public. `false` makes it private again.
    pub public: Option<bool>,
    /// `true` dismisses the project's notice.
    pub dismiss_notice: Option<bool>,
    /// The branch whose builds become the baseline automatically.
    pub default_branch: Option<String>,
    /// `review` (CI passes, the check waits for review), `strict` (CI fails on unreviewed changes) or `wait`.
    pub ci_mode: Option<String>,
    /// The PDF renderer: `pdfbox` or `mutool`.
    pub renderer: Option<String>,
    /// Render resolution for documents, 36 to 600.
    pub dpi: Option<i32>,
    /// The diff threshold, 0 to 1: 0 compares exactly; above 0 it's pixelmatch's colour threshold (how different a
    /// pixel's colour must be to count), and anti-aliased pixels are ignored.
    pub threshold: Option<f64>,
    /// How much of a page may change, after the threshold and masks, and still count as within tolerance rather than
    /// a change: a pixel count (`200px`) or a percentage of the page (`0.5%`). Pages within it are shown, never hidden;
    /// a page that changes size always counts. An empty string turns it off (the default).
    pub max_changed: Option<String>,
    /// Ignore anti-aliasing differences in images.
    pub ignore_anti_aliasing: Option<bool>,
    /// Values in text snapshots that change on every run, ignored when comparing. Replaces the project's rules. Each
    /// rule names the snapshots it applies to with a glob (`api/invoices/**`; `**` for every snapshot). A build's
    /// `visualci.yml` replaces these rules when it has `ignore`.
    pub ignore_rules: Option<Vec<ScopedIgnoreRule>>,
}

/// Why a project wasn't made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The slug isn't lowercase letters, digits and dashes (or is `billing`): the message says so.
    InvalidSlug(&'static str),
    /// The organization already has a project with the slug, found first or by the unique index when two requests
    /// raced. Each caller words it as today's server did.
    Taken,
}

/// The message for a slug that isn't valid.
pub const INVALID_SLUG: &str =
    "project slugs use lowercase letters, digits and dashes, and can't be billing, repositories or settings";

/// Whether a database error is a unique violation (PostgreSQL's 23505): a row another request inserted first.
#[must_use]
pub fn is_unique_violation(e: &laravel::Error) -> bool {
    let text = format!("{e:#}");
    text.contains("23505") || text.contains("duplicate key value violates unique constraint")
}

/// Make a project in an organization, with the organization's settings for new projects and its gallery off. Every
/// way to make one (the web app, MCP, a GitHub App import) comes through here, so they share one set of defaults.
///
/// # Errors
/// `Ok(Err(_))` for a slug that isn't valid or is taken; `Err` on a database error.
pub async fn create(organization_id: i64, slug: &str, name: &str) -> laravel::Result<Result<Project, Refused>> {
    if !valid_slug(slug) {
        return Ok(Err(Refused::InvalidSlug(INVALID_SLUG)));
    }
    let taken =
        Project::live().filter(Project::organization_id.eq(organization_id) & Project::slug.eq(slug)).exists().await?;
    if taken {
        return Ok(Err(Refused::Taken));
    }
    let name = name.trim();
    // It starts with the organization's defaults for new projects, and with its gallery off: nothing is public until
    // someone turns the gallery on, whatever visualci.yml's `gallery` asks for (the build's warnings say so).
    let org = crate::models::Organization::find_or_fail(organization_id).await?;
    match laravel::model::create!(Project {
        pid: laravel::str::uuid7(),
        organization_id: organization_id,
        slug: slug,
        name: name,
        threshold: org.project_threshold,
        comment_when_unchanged: org.project_comment_when_unchanged,
        gallery_enabled: false,
    })
    .await
    {
        Ok(project) => Ok(Ok(project)),
        // Another request made the same slug between the check and the insert.
        Err(e) if is_unique_violation(&e) => Ok(Err(Refused::Taken)),
        Err(e) => Err(e),
    }
}

/// The repository its newest CI build named (`environment_info.repository_url`), for suggesting a link.
///
/// # Errors
/// On a database error.
pub async fn repository_seen_in_ci(project: &Project) -> laravel::Result<Option<String>> {
    let project_id = project.id;
    let info: Option<serde_json::Value> = laravel::db::query!(
        "SELECT environment_info FROM builds WHERE project_id = {project_id} AND mode = 'ci' ORDER BY id DESC LIMIT 1"
    )
    .scalar()
    .await?;
    Ok(info
        .as_ref()
        .and_then(|i| i.get("repository_url"))
        .and_then(|v| v.as_str())
        .and_then(crate::forge::Repository::parse)
        .map(|r| r.url))
}

/// Apply a settings change, checking every field first. The repository link isn't set here: it needs the forge to agree
/// (subdomains' `forge::link::link_repository`), which callers do first. Turning the gallery off purges what it
/// published first.
///
/// # Errors
/// `Ok(Err(message))` for a value that isn't valid; `Err` on a database error.
pub async fn change_settings(
    project: Project,
    by: Option<i64>,
    p: SettingsChange,
) -> laravel::Result<Result<Project, String>> {
    let new_slug = p.slug.as_deref().map(str::trim).filter(|s| *s != project.slug).map(str::to_string);
    if let Some(slug) = &new_slug {
        if !valid_slug(slug) {
            return Ok(Err("slug must be lowercase letters, digits and dashes, at most 60 characters".into()));
        }
        let taken = Project::live()
            .filter(Project::organization_id.eq(project.organization_id) & Project::slug.eq(slug.as_str()))
            .exists()
            .await?;
        if taken {
            return Ok(Err(format!("the organization already has a project called {slug}")));
        }
    }
    // A private repository's screenshots stay private: only a project whose repository the forge says is public can
    // be made public.
    if p.public == Some(true) && !project.public && !project.repository_public {
        return Ok(Err("only a project linked to a public repository can be public".into()));
    }
    if let Some(m) = &p.ci_mode
        && !["review", "strict", "wait"].contains(&m.as_str())
    {
        return Ok(Err("ci_mode must be review, strict or wait".into()));
    }
    if let Some(r) = &p.renderer
        && !["pdfbox", "mutool"].contains(&r.as_str())
    {
        return Ok(Err("renderer must be pdfbox or mutool".into()));
    }
    if p.dpi.is_some_and(|d| !(36..=600).contains(&d)) {
        return Ok(Err("dpi must be 36 to 600".into()));
    }
    if p.threshold.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
        return Ok(Err("threshold must be between 0 and 1".into()));
    }
    let max_changed = match p.max_changed.as_deref().map(str::trim) {
        None => project.max_changed.clone(),
        Some("") => None,
        Some(v) => match v.parse::<visualci_core::tolerance::MaxChanged>() {
            Ok(t) => Some(t.to_string()),
            Err(e) => return Ok(Err(e)),
        },
    };
    if p.receive_timeout_minutes.is_some_and(|m| !RECEIVE_TIMEOUT_MINUTES.contains(&m)) {
        return Ok(Err(format!(
            "receive_timeout_minutes must be {} to {} minutes",
            RECEIVE_TIMEOUT_MINUTES.start(),
            RECEIVE_TIMEOUT_MINUTES.end()
        )));
    }
    let ignore_rules = match p.ignore_rules {
        Some(rules) => {
            let clean = |v: Vec<String>| -> Vec<String> {
                v.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
            };
            let rules: Vec<ScopedIgnoreRule> = rules
                .into_iter()
                .map(|r| ScopedIgnoreRule {
                    snapshots: r.snapshots.trim().to_string(),
                    json_paths: clean(r.json_paths),
                    text_patterns: clean(r.text_patterns),
                    pdf_text_patterns: clean(r.pdf_text_patterns),
                    region: r.region,
                    rects: r.rects,
                })
                .collect();
            if let Err(e) = visualci_core::config::validate_ignore_rules(&rules) {
                return Ok(Err(e));
            }
            Some(serde_json::to_value(rules).unwrap_or_default())
        }
        None => None,
    };
    let rules = super::approver_lists::Change {
        mode: p.approvers_mode.clone(),
        cant_approve: p.cant_approve.clone(),
        approvers: p.approvers.clone(),
    };
    if let Err(refused) = super::approver_lists::change(&project, by, rules).await? {
        return Ok(Err(refused));
    }
    let turned_off = p.gallery_enabled == Some(false) && project.gallery_enabled;
    let renamed_from = new_slug.is_some().then(|| project.slug.clone());
    if turned_off {
        super::gallery::purge_project(project.id).await?;
    }
    let mut project = project;
    let slug = new_slug.unwrap_or_else(|| project.slug.clone());
    let name = p.name.unwrap_or_else(|| project.name.clone());
    let tokens_can_approve = p.tokens_can_approve.unwrap_or(project.tokens_can_approve);
    // Saved by approver_lists::change above; kept here so the project answered back shows the new mode
    let approvers_mode = p.approvers_mode.unwrap_or_else(|| project.approvers_mode.clone());
    let comment_when_unchanged = p.comment_when_unchanged.unwrap_or(project.comment_when_unchanged);
    let receive_timeout_minutes = p.receive_timeout_minutes.unwrap_or(project.receive_timeout_minutes);
    let gallery_enabled = p.gallery_enabled.unwrap_or(project.gallery_enabled);
    let public = p.public.unwrap_or(project.public);
    let visibility_changed = public != project.public;
    let notice = if p.dismiss_notice == Some(true) { None } else { project.notice.clone() };
    let default_branch = p.default_branch.unwrap_or_else(|| project.default_branch.clone());
    let ci_mode = p.ci_mode.unwrap_or_else(|| project.ci_mode.clone());
    let renderer = p.renderer.unwrap_or_else(|| project.renderer.clone());
    let dpi = p.dpi.unwrap_or(project.dpi);
    let threshold = p.threshold.unwrap_or(project.threshold);
    let ignore_anti_aliasing = p.ignore_anti_aliasing.unwrap_or(project.ignore_anti_aliasing);
    let ignore_rules = ignore_rules.unwrap_or_else(|| project.ignore_rules.clone());
    laravel::model::update!(project {
        slug,
        name,
        tokens_can_approve,
        approvers_mode,
        comment_when_unchanged,
        receive_timeout_minutes,
        gallery_enabled,
        public,
        notice,
        default_branch,
        ci_mode,
        renderer,
        dpi,
        threshold,
        max_changed,
        ignore_anti_aliasing,
        ignore_rules,
    })
    .await?;
    // Its gallery manifest links to its builds only while they're public (sc-10006).
    if visibility_changed {
        super::gallery::purge_manifest(project.id).await?;
    }
    // Its gallery's URLs under the old slug, which Cloudflare would serve for a day: a manifest cached there before the
    // rename could still link to builds made private since.
    if let Some(old) = &renamed_from {
        super::gallery::purge_old_project_slug(project.id, old).await?;
    }
    // Its thumbnails go with it, in the background.
    if turned_off {
        crate::jobs::gallery_thumbs::SyncGalleryThumbs { project_id: project.id }.dispatch().await?;
    }
    Ok(Ok(project))
}
