use loco_rs::prelude::*;

pub use super::_entities::projects::{self, ActiveModel, Entity, Model};
use visualci_core::snapshot_text::{CompiledRules, IgnoreRules};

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

    /// The project with this slug in the organization, or the project that was renamed from it.
    ///
    /// # Errors
    /// `EntityNotFound` when there's no such project.
    pub async fn find_by_slugs(db: &impl ConnectionTrait, org_slug: &str, slug: &str) -> ModelResult<Self> {
        let org = organizations::Model::find_by_slug(db, org_slug).await?;
        if let Some(p) = Entity::find()
            .filter(projects::Column::OrganizationId.eq(org.id))
            .filter(projects::Column::Slug.eq(slug))
            .one(db)
            .await?
        {
            return Ok(p);
        }
        let row = db
            .query_one_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "SELECT project_id FROM project_slug_redirects WHERE organization_id = $1 AND old_slug = $2",
                [org.id.into(), slug.into()],
            ))
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        Self::find_by_id(db, row.try_get("", "project_id")?).await
    }

    /// Drop a redirect from `slug` in the organization: a project now has that slug for real.
    async fn release_slug(db: &impl ConnectionTrait, organization_id: i64, slug: &str) -> ModelResult<()> {
        db.execute_raw(sea_orm::Statement::from_sql_and_values(
            sea_orm::DbBackend::Postgres,
            "DELETE FROM project_slug_redirects WHERE organization_id = $1 AND old_slug = $2",
            [organization_id.into(), slug.into()],
        ))
        .await?;
        Ok(())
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
        Self::release_slug(db, organization_id, slug).await?;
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

    /// The render cache key for this project's documents: the engine, its settings and the renderer image's version.
    /// Changing any of them means new renders.
    pub fn renderer_key(&self, engine: Option<&str>, renderer_version: &str) -> String {
        format!("{}/{}dpi/{}", engine.unwrap_or(&self.renderer), self.dpi, renderer_version)
    }

    /// The project's ignore rules for text snapshots (JSON paths and regular expressions).
    pub fn ignore_rules(&self) -> IgnoreRules {
        serde_json::from_value(self.ignore_rules.clone()).unwrap_or_default()
    }

    /// The ignore rules, parsed. Rules are checked when they're saved, so this only falls back to none for rules
    /// saved by something else.
    pub fn compiled_ignore_rules(&self) -> CompiledRules {
        self.ignore_rules().compile().unwrap_or_else(|e| {
            tracing::warn!(project = self.id, error = %e, "invalid ignore rules");
            CompiledRules::default()
        })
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

/// A project's settings, as the web app shows them and the MCP server returns them.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Settings {
    pub slug: String,
    pub name: String,
    pub github_repo: Option<String>,
    pub github_installation_id: Option<i64>,
    pub default_branch: String,
    pub ci_mode: String,
    pub renderer: String,
    pub dpi: i32,
    pub threshold: f64,
    pub ignore_anti_aliasing: bool,
    pub ai_summaries: bool,
    pub ignore_rules: IgnoreRules,
}

impl From<&Model> for Settings {
    fn from(p: &Model) -> Self {
        Self {
            slug: p.slug.clone(),
            name: p.name.clone(),
            github_repo: p.github_repo.clone(),
            github_installation_id: p.github_installation_id,
            default_branch: p.default_branch.clone(),
            ci_mode: p.ci_mode.clone(),
            renderer: p.renderer.clone(),
            dpi: p.dpi,
            threshold: p.threshold,
            ignore_anti_aliasing: p.ignore_anti_aliasing,
            ai_summaries: p.ai_summaries,
            ignore_rules: p.ignore_rules(),
        }
    }
}

/// Changes to a project's settings; fields left out stay as they are.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct SettingsChange {
    /// A new slug, renaming the project (`acme/old` → `acme/new`): lowercase letters, digits and dashes. Its builds,
    /// baselines and tokens stay; the old URLs and `acme/old` keep working.
    pub slug: Option<String>,
    /// The project's display name.
    pub name: Option<String>,
    /// The GitHub repository whose pull requests get VisualCI's check, as `owner/repo`; an empty string unlinks it.
    pub github_repo: Option<String>,
    /// The VisualCI GitHub App's installation on that repository's account.
    pub github_installation_id: Option<i64>,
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
    /// AI summaries of changes (switched off on visualci.com).
    pub ai_summaries: Option<bool>,
    /// Values in text snapshots that change on every run, ignored when comparing. Replaces the project's rules.
    pub ignore_rules: Option<IgnoreRulesChange>,
}

/// Ignore rules for text snapshots: the matching values are replaced with `[ignored]` before comparing.
#[derive(Debug, Default, serde::Deserialize, schemars::JsonSchema)]
pub struct IgnoreRulesChange {
    /// JSON paths whose values are ignored in JSON snapshots: `$.generated_at`, `$.items[*].id`, `$..request_id`.
    #[serde(default)]
    pub json_paths: Vec<String>,
    /// Regular expressions (Rust syntax); matching text is ignored in every text snapshot, e.g. `\d{4}-\d{2}-\d{2}`.
    #[serde(default)]
    pub text_patterns: Vec<String>,
}

impl Model {
    /// Apply a settings change, validating every field first.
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
            Some(r) => {
                let clean =
                    |v: Vec<String>| v.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                let rules = IgnoreRules { json_paths: clean(r.json_paths), text_patterns: clean(r.text_patterns) };
                rules.compile().map_err(ModelError::Message)?;
                Some(rules)
            }
            None => None,
        };
        let (organization_id, old_slug, project_id) = (self.organization_id, self.slug.clone(), self.id);
        let mut a = self.into_active_model();
        if let Some(rules) = ignore_rules {
            a.ignore_rules = Set(serde_json::to_value(rules).unwrap_or_default());
        }
        if let Some(slug) = new_slug {
            // The old slug points here from now on; a redirect someone else's old name left on the new slug goes.
            Self::release_slug(db, organization_id, &slug).await?;
            db.execute_raw(sea_orm::Statement::from_sql_and_values(
                sea_orm::DbBackend::Postgres,
                "INSERT INTO project_slug_redirects (organization_id, old_slug, project_id) VALUES ($1, $2, $3) \
                 ON CONFLICT (organization_id, old_slug) DO UPDATE SET project_id = EXCLUDED.project_id",
                [organization_id.into(), old_slug.into(), project_id.into()],
            ))
            .await?;
            a.slug = Set(slug);
        }
        if let Some(v) = p.name {
            a.name = Set(v);
        }
        if let Some(v) = p.github_repo {
            a.github_repo = Set((!v.is_empty()).then_some(v));
        }
        if let Some(v) = p.github_installation_id {
            a.github_installation_id = Set(Some(v));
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
        if let Some(v) = p.ai_summaries {
            a.ai_summaries = Set(v);
        }
        Ok(a.update(db).await?)
    }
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
