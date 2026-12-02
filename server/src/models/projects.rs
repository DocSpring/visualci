use loco_rs::prelude::*;

pub use super::_entities::projects::{self, ActiveModel, Entity, Model};
use visualci_core::config::{self, ScopedIgnoreRule};

use super::organizations;

impl ActiveModelBehavior for ActiveModel {}

impl Model {
    /// # Errors
    /// `EntityNotFound` when there's no such project.
    pub async fn find_by_pid(db: &impl ConnectionTrait, pid: Uuid) -> ModelResult<Self> {
        Entity::find().filter(projects::Column::Pid.eq(pid)).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// # Errors
    /// `EntityNotFound` when there's no such project.
    pub async fn find_by_id(db: &impl ConnectionTrait, id: i64) -> ModelResult<Self> {
        Entity::find_by_id(id).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// # Errors
    /// `EntityNotFound` when there's no such project.
    pub async fn find_by_slugs(db: &impl ConnectionTrait, org_slug: &str, slug: &str) -> ModelResult<Self> {
        let org = organizations::Model::find_by_slug(db, org_slug).await?;
        Entity::find()
            .filter(projects::Column::OrganizationId.eq(org.id))
            .filter(projects::Column::Slug.eq(slug))
            .one(db)
            .await?
            .ok_or(ModelError::EntityNotFound)
    }

    /// # Errors
    /// On a database error.
    pub async fn for_organization(db: &impl ConnectionTrait, organization_id: i64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .filter(projects::Column::OrganizationId.eq(organization_id))
            .order_by_asc(projects::Column::Slug)
            .all(db)
            .await?)
    }

    /// How many of an organization's projects draw from the open source pool.
    ///
    /// # Errors
    /// On a database error.
    pub async fn open_source_count(db: &impl ConnectionTrait, organization_id: i64) -> ModelResult<u64> {
        Ok(Entity::find()
            .filter(projects::Column::OrganizationId.eq(organization_id))
            .filter(projects::Column::OpenSource.eq(true))
            .filter(projects::Column::Public.eq(true))
            .filter(projects::Column::OpenSourceWithdrawn.eq(false))
            .count(db)
            .await?)
    }

    /// # Errors
    /// `EntityAlreadyExists` when the organization has a project with this slug.
    pub async fn create(db: &DatabaseConnection, organization_id: i64, slug: &str, name: &str) -> ModelResult<Self> {
        if Entity::find()
            .filter(projects::Column::OrganizationId.eq(organization_id))
            .filter(projects::Column::Slug.eq(slug))
            .one(db)
            .await?
            .is_some()
        {
            return Err(ModelError::EntityAlreadyExists {});
        }
        Ok(ActiveModel {
            pid: Set(Uuid::new_v4()),
            organization_id: Set(organization_id),
            slug: Set(slug.to_string()),
            name: Set(name.to_string()),
            ..Default::default()
        }
        .insert(db)
        .await?)
    }

    /// The project's default ignore rules for text snapshots, each scoped to a snapshot glob. A build's
    /// `visualci.yml` replaces them when it has `ignore`.
    pub fn ignore_rules(&self) -> Vec<ScopedIgnoreRule> {
        // Rules are checked when they're saved; one that no longer reads is skipped on its own, not the whole list.
        let items = match &self.ignore_rules {
            serde_json::Value::Array(items) => items.clone(),
            _ => return vec![],
        };
        items
            .into_iter()
            .filter_map(|v| {
                serde_json::from_value::<ScopedIgnoreRule>(v.clone())
                    .inspect_err(
                        |e| tracing::warn!(project = self.id, rule = %v, error = %e, "skipping a stored ignore rule"),
                    )
                    .ok()
            })
            .collect()
    }

    /// Diff options for a snapshot, from its own overrides or the project's defaults.
    pub fn diff_options(
        &self,
        threshold: Option<f64>,
        ignore_anti_aliasing: Option<bool>,
    ) -> visualci_core::diff::DiffOptions {
        visualci_core::diff::DiffOptions {
            threshold: threshold.unwrap_or(self.threshold),
            ignore_anti_aliasing: ignore_anti_aliasing.unwrap_or(self.ignore_anti_aliasing),
        }
    }
}

/// Whether a project's credits come from the open source pool: the forge verified it, it's public on VisualCI (its
/// builds are part of the deal), and staff haven't withdrawn it.
#[must_use]
pub fn counts_as_open_source(p: &Model) -> bool {
    p.open_source && p.public && !p.open_source_withdrawn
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
    /// Whether VisualCI comments on a pull request whose builds are all unchanged. Off by default: the VisualCI check
    /// still passes, and a comment already there (an earlier build had changes) keeps being updated.
    pub comment_when_unchanged: bool,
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
    pub ignore_anti_aliasing: bool,
    pub ignore_rules: Vec<ScopedIgnoreRule>,
}

impl From<&Model> for Settings {
    fn from(p: &Model) -> Self {
        Self {
            slug: p.slug.clone(),
            name: p.name.clone(),
            forge: p.forge.clone(),
            repository_url: p.repository_url.clone(),
            forge_app_installed: p.forge_installation.is_some(),
            forge_webhook_at: p.forge_webhook_at.map(|d| d.to_rfc3339()),
            gallery_enabled: p.gallery_enabled,
            tokens_can_approve: p.tokens_can_approve,
            comment_when_unchanged: p.comment_when_unchanged,
            public: p.public,
            repository_public: p.repository_public,
            open_source: p.open_source,
            open_source_note: p.open_source_note.clone(),
            open_source_pool: counts_as_open_source(p),
            open_source_withdrawn: p.open_source_withdrawn,
            notice: p.notice.clone(),
            default_branch: p.default_branch.clone(),
            ci_mode: p.ci_mode.clone(),
            renderer: p.renderer.clone(),
            dpi: p.dpi,
            threshold: p.threshold,
            ignore_anti_aliasing: p.ignore_anti_aliasing,
            ignore_rules: p.ignore_rules(),
        }
    }
}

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
    /// permission on it.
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
    /// `false`: project tokens can't approve changes (people do); `true` lets CI's agents approve again.
    pub tokens_can_approve: Option<bool>,
    /// `true`: comment on pull requests even when nothing changed. `false` (the default): a pull request whose builds
    /// are all unchanged gets no comment, only the passing check; a comment already there keeps being updated.
    pub comment_when_unchanged: Option<bool>,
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
    /// Ignore anti-aliasing differences in images.
    pub ignore_anti_aliasing: Option<bool>,
    /// Values in text snapshots that change on every run, ignored when comparing. Replaces the project's rules. Each
    /// rule names the snapshots it applies to with a glob (`api/invoices/**`; `**` for every snapshot). A build's
    /// `visualci.yml` replaces these rules when it has `ignore`.
    pub ignore_rules: Option<Vec<ScopedIgnoreRule>>,
}

impl Model {
    /// Whether any of its builds has had a PDF.
    ///
    /// # Errors
    /// On a database error.
    pub async fn has_documents(&self, db: &impl ConnectionTrait) -> ModelResult<bool> {
        let row = db
            .query_one_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "SELECT EXISTS (SELECT 1 FROM snapshots s JOIN builds b ON b.id = s.build_id \
                   WHERE b.project_id = $1 AND s.kind = 'document') AS any",
                [self.id.into()],
            ))
            .await?;
        Ok(row.and_then(|r| r.try_get::<bool>("", "any").ok()).unwrap_or(false))
    }

    /// The repository its newest CI build named (`environment_info.repository_url`), for suggesting a link.
    ///
    /// # Errors
    /// On a database error.
    pub async fn repository_seen_in_ci(&self, db: &impl ConnectionTrait) -> ModelResult<Option<String>> {
        use super::_entities::builds;
        let build = builds::Entity::find()
            .filter(builds::Column::ProjectId.eq(self.id))
            .filter(builds::Column::Mode.eq("ci"))
            .order_by_desc(builds::Column::Id)
            .one(db)
            .await?;
        Ok(build
            .and_then(|b| b.environment_info.get("repository_url").and_then(|v| v.as_str()).map(str::to_string))
            .and_then(|u| crate::forge::Repository::parse(&u))
            .map(|r| r.url))
    }

    /// Apply a settings change, validating every field first. The repository link isn't set here: it needs the forge
    /// to agree (`access::link_repository`), which callers do first.
    ///
    /// # Errors
    /// `ModelError::Message` for an invalid value, or a database error.
    pub async fn change_settings(self, db: &DatabaseConnection, p: SettingsChange) -> ModelResult<Self> {
        let new_slug = p.slug.as_deref().map(str::trim).filter(|s| *s != self.slug).map(str::to_string);
        if let Some(slug) = &new_slug {
            if !valid_slug(slug) {
                return Err(ModelError::Message(
                    "slug must be lowercase letters, digits and dashes, at most 60 characters".into(),
                ));
            }
            let taken = Entity::find()
                .filter(projects::Column::OrganizationId.eq(self.organization_id))
                .filter(projects::Column::Slug.eq(slug.as_str()))
                .one(db)
                .await?
                .is_some();
            if taken {
                return Err(ModelError::Message(format!("the organization already has a project called {slug}")));
            }
        }
        // A private repository's screenshots stay private: only a project whose repository the forge says is
        // public can be made public.
        if p.public == Some(true) && !self.public && !self.repository_public {
            return Err(ModelError::Message("only a project linked to a public repository can be public".into()));
        }
        if let Some(m) = &p.ci_mode
            && !["review", "strict", "wait"].contains(&m.as_str())
        {
            return Err(ModelError::Message("ci_mode must be review, strict or wait".into()));
        }
        if let Some(r) = &p.renderer
            && !["pdfbox", "mutool"].contains(&r.as_str())
        {
            return Err(ModelError::Message("renderer must be pdfbox or mutool".into()));
        }
        if p.dpi.is_some_and(|d| !(36..=600).contains(&d)) {
            return Err(ModelError::Message("dpi must be 36 to 600".into()));
        }
        if p.threshold.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
            return Err(ModelError::Message("threshold must be between 0 and 1".into()));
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
                    })
                    .collect();
                config::validate_ignore_rules(&rules).map_err(ModelError::Message)?;
                Some(rules)
            }
            None => None,
        };
        let mut a = self.into_active_model();
        if let Some(rules) = ignore_rules {
            a.ignore_rules = Set(serde_json::to_value(rules).unwrap_or_default());
        }
        if let Some(slug) = new_slug {
            a.slug = Set(slug);
        }
        if let Some(v) = p.name {
            a.name = Set(v);
        }
        if let Some(v) = p.tokens_can_approve {
            a.tokens_can_approve = Set(v);
        }
        if let Some(v) = p.comment_when_unchanged {
            a.comment_when_unchanged = Set(v);
        }
        if let Some(v) = p.gallery_enabled {
            a.gallery_enabled = Set(v);
        }
        if let Some(v) = p.public {
            a.public = Set(v);
        }
        if p.dismiss_notice == Some(true) {
            a.notice = Set(None);
        }
        if let Some(v) = p.default_branch {
            a.default_branch = Set(v);
        }
        if let Some(v) = p.ci_mode {
            a.ci_mode = Set(v);
        }
        if let Some(v) = p.renderer {
            a.renderer = Set(v);
        }
        if let Some(v) = p.dpi {
            a.dpi = Set(v);
        }
        if let Some(v) = p.threshold {
            a.threshold = Set(v);
        }
        if let Some(v) = p.ignore_anti_aliasing {
            a.ignore_anti_aliasing = Set(v);
        }
        Ok(a.update(db).await?)
    }
}

/// The render cache key for documents: the engine, its settings and the renderer image's version. Changing any of
/// them means new renders.
pub fn renderer_key(engine: &str, dpi: i32, renderer_version: &str) -> String {
    format!("{engine}/{dpi}dpi/{renderer_version}")
}

/// Lowercase letters, digits and dashes, at most 60, and not `billing` (the organization's billing page is
/// `app.visualci.com/<org>/billing`).
#[must_use]
pub fn valid_slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 60
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && s != "billing"
}
