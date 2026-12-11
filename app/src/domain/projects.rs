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

/// Where a snapshot's threshold or anti-aliasing setting came from: its own upload's, the build's visualci.yml, the
/// project's settings, or the default for its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionSource {
    Snapshot,
    #[serde(rename = "visualci.yml")]
    File,
    Project,
    Default,
}

/// A snapshot's diff options and where each came from.
#[derive(Clone, Copy, Debug)]
pub struct Effective {
    pub options: visualci_core::diff::DiffOptions,
    pub threshold_from: OptionSource,
    pub anti_aliasing_from: OptionSource,
}

impl Effective {
    /// As the API and MCP show it: `{"threshold": 0.05, "threshold_from": "default", "ignore_anti_aliasing": true,
    /// "anti_aliasing_from": "default"}`.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "threshold": self.options.threshold,
            "threshold_from": self.threshold_from,
            "ignore_anti_aliasing": self.options.ignore_anti_aliasing,
            "anti_aliasing_from": self.anti_aliasing_from,
        })
    }
}

/// The options a snapshot of this kind is compared with when nothing sets them: a screenshot (`image`) 0.05 with
/// anti-aliasing skipped, which absorbs what a browser's text and edge rendering varies between runs; anything else (a
/// PDF's rendered pages) exact.
#[must_use]
pub fn default_options(kind: &str) -> visualci_core::diff::DiffOptions {
    if kind == "image" { visualci_core::diff::DiffOptions::SCREENSHOT } else { visualci_core::diff::DiffOptions::EXACT }
}

/// Diff options for a snapshot of `kind`: each of the threshold and the anti-aliasing setting from the first that
/// sets it of the snapshot's own (`snapshot`), the build's visualci.yml (`file`), the project's settings, and the
/// default for the kind ([`default_options`]).
#[must_use]
pub fn effective_options(
    project: &Project,
    kind: &str,
    snapshot: (Option<f64>, Option<bool>),
    file: (Option<f64>, Option<bool>),
) -> Effective {
    let default = default_options(kind);
    let pick = |own: Option<f64>, file: Option<f64>, project: Option<f64>, default: f64| match (own, file, project) {
        (Some(v), _, _) => (v, OptionSource::Snapshot),
        (None, Some(v), _) => (v, OptionSource::File),
        (None, None, Some(v)) => (v, OptionSource::Project),
        (None, None, None) => (default, OptionSource::Default),
    };
    let (threshold, threshold_from) = pick(snapshot.0, file.0, project.threshold, default.threshold);
    let as_f = |b: Option<bool>| b.map(|b| if b { 1.0 } else { 0.0 });
    let (aa, anti_aliasing_from) = pick(
        as_f(snapshot.1),
        as_f(file.1),
        as_f(project.ignore_anti_aliasing),
        if default.ignore_anti_aliasing { 1.0 } else { 0.0 },
    );
    Effective {
        options: visualci_core::diff::DiffOptions { threshold, ignore_anti_aliasing: aa > 0.5 },
        threshold_from,
        anti_aliasing_from,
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

pub use super::project_settings::Settings;

/// The receive timeouts a project may have, in minutes (`projects.receive_timeout_minutes`'s check).
pub const RECEIVE_TIMEOUT_MINUTES: std::ops::RangeInclusive<i32> = 10..=360;

/// Changes to a project's settings; fields left out stay as they are.
/// What a settings change that names `public` is told: there's no such setting.
pub const PUBLIC_FOLLOWS_REPOSITORY: &str = "a project is public exactly when its linked repository is public: make \
     the repository public or private on GitHub or GitLab, and the project follows within the hour";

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
    /// Not a setting (sc-12351): a project is public exactly when its linked repository is. Left out of the schema;
    /// a value other than the project's own is refused, so a client that still sends one learns why.
    #[schemars(skip)]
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
    /// Ignore anti-aliasing differences in images, at any threshold (0 included: colours otherwise exact).
    pub ignore_anti_aliasing: Option<bool>,
    /// `true` puts `threshold` and `ignore_anti_aliasing` back to the defaults for each snapshot's kind: a screenshot
    /// 0.05 with anti-aliasing skipped, a PDF exact. Taken before `threshold` and `ignore_anti_aliasing`, so either can
    /// still be set in the same request.
    pub default_diff_options: Option<bool>,
    /// Values in text snapshots that change on every run, ignored when comparing. Replaces the project's rules. Each
    /// rule names the snapshots it applies to with a glob (`api/invoices/**`; `**` for every snapshot). A build's
    /// `visualci.yml` replaces these rules when it has `ignore`.
    pub ignore_rules: Option<Vec<ScopedIgnoreRule>>,
    /// Where VisualCI posts the project's build events (`build.waiting`, `build.completed`): an `https://` URL on a
    /// public address. An empty string removes the webhook and its secret. A person's to set, never a project token.
    pub webhook_url: Option<String>,
    /// The secret that signs each delivery (`X-VisualCI-Signature-256`, HMAC-SHA256 as GitHub's): at least 16
    /// characters, needed with a first `webhook_url`. Stored encrypted; never shown again.
    pub webhook_secret: Option<String>,
    /// `true` (the default): when a build's changes have waited 15 minutes for a review, the people who can approve
    /// get an email (each can turn these off) and `slack_webhook_url` gets a message, at most once in 24 hours per
    /// pull request. `false` sends neither.
    pub review_reminders: Option<bool>,
    /// A Slack incoming webhook URL (`https://hooks.slack.com/services/...`, made in Slack for one channel) that
    /// review reminders post to. Stored encrypted; settings show only its last four characters. An empty string
    /// removes it. A person's to set, never a project token.
    pub slack_webhook_url: Option<String>,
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
        // An organization that set a threshold for new projects set it before anti-aliasing had a default, when
        // every project counted it: they keep counting it. One that never set one starts with the defaults.
        ignore_anti_aliasing: org.project_threshold.map(|_| false),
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
    // Public follows the repository (`forge::visibility::follow_repository`): nobody chooses it.
    if p.public.is_some_and(|public| public != project.public) {
        return Ok(Err(PUBLIC_FOLLOWS_REPOSITORY.into()));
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
    // Checked with the rest, before anything is saved
    let webhook = match super::project_webhooks::check(&project, p.webhook_url.as_deref(), p.webhook_secret.as_deref())?
    {
        Ok(change) => change,
        Err(why) => return Ok(Err(why)),
    };
    let slack = match super::slack::check(p.slack_webhook_url.as_deref())? {
        Ok(change) => change,
        Err(why) => return Ok(Err(why)),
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
    let review_reminders = p.review_reminders.unwrap_or(project.review_reminders);
    let gallery_enabled = p.gallery_enabled.unwrap_or(project.gallery_enabled);
    let branch_changed = p.default_branch.as_ref().is_some_and(|b| *b != project.default_branch);
    let notice = if p.dismiss_notice == Some(true) { None } else { project.notice.clone() };
    let default_branch = p.default_branch.unwrap_or_else(|| project.default_branch.clone());
    let ci_mode = p.ci_mode.unwrap_or_else(|| project.ci_mode.clone());
    let renderer = p.renderer.unwrap_or_else(|| project.renderer.clone());
    let dpi = p.dpi.unwrap_or(project.dpi);
    let reset = p.default_diff_options == Some(true);
    let threshold = p.threshold.or(if reset { None } else { project.threshold });
    let ignore_anti_aliasing = p.ignore_anti_aliasing.or(if reset { None } else { project.ignore_anti_aliasing });
    let ignore_rules = ignore_rules.unwrap_or_else(|| project.ignore_rules.clone());
    let webhook_changed = webhook.is_some() || slack.is_some();
    if let Some(change) = webhook {
        super::project_webhooks::save(project.id, change).await?;
    }
    super::slack::save(project.id, slack).await?;
    laravel::model::update!(project {
        slug,
        name,
        tokens_can_approve,
        approvers_mode,
        comment_when_unchanged,
        receive_timeout_minutes,
        review_reminders,
        gallery_enabled,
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
    // Its README badges read its default branch. After a rename, under the old slug too (a public badge there was
    // cached for a day). A change of visibility purges them where it happens (`forge::visibility`).
    if branch_changed || renamed_from.is_some() {
        let org = crate::models::Organization::find_or_fail(project.organization_id).await?;
        super::badges::purge(&org.slug, &project.slug).await?;
        if let Some(old) = &renamed_from {
            super::badges::purge(&org.slug, old).await?;
        }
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
    if webhook_changed {
        return Ok(Ok(Project::find_or_fail(project.id).await?));
    }
    Ok(Ok(project))
}
