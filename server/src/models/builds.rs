//! Builds: one CI (or local) run of a project. A build receives snapshots, waits for their renders, compares them
//! with the baseline build and concludes `unchanged`, `changes` or `failed`.

use std::collections::HashMap;

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement};
use serde::{Deserialize, Serialize};

pub use super::_entities::builds::{self, ActiveModel, Entity, Model};
use super::{
    _entities::reviews,
    blobs, organizations, projects, renders,
    snapshots::{self, SnapshotParams},
};
use crate::blobstore::BlobStore;

impl ActiveModelBehavior for ActiveModel {}

/// Credits, by what each thing costs to run. A snapshot check (the fingerprint lookup for every snapshot a build sends,
/// changed or not) is the unit: it's what grows with the size of a test suite, so a large suite with settled baselines
/// still uses a plan's worth. A text diff (JSON, HTML, plain text) is cheap; an image diff (a page or a screenshot)
/// costs more; drawing a PDF page costs the most.
pub const CREDITS_PER_SNAPSHOT_CHECK: i64 = 1;
/// A group of snapshots whose hash matched its baseline's (`models::build_groups`), or a whole build whose manifest
/// matched: its snapshots are carried forward, not checked one by one.
pub const CREDITS_PER_GROUP_CHECK: i64 = 1;
pub const CREDITS_PER_TEXT_DIFF: i64 = 5;
pub const CREDITS_PER_IMAGE_DIFF: i64 = 10;
pub const CREDITS_PER_RENDERED_PAGE: i64 = 20;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    pub commit: String,
    pub branch: String,
    #[serde(default, deserialize_with = "crate::lenient::optional")]
    pub pr_number: Option<i32>,
    /// Ancestor commits, nearest first, for finding the baseline.
    #[serde(default)]
    pub parent_commits: Vec<String>,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default = "default_shards", deserialize_with = "crate::lenient::number")]
    pub shard_total: i32,
    /// The build only has some of the project's snapshots: missing ones aren't "removed".
    #[serde(default)]
    pub subset: bool,
    /// Parallel shards that each create the build pass the same nonce (e.g. the CI workflow id) and all get the
    /// same build back.
    pub nonce: Option<String>,
    /// The repository's `visualci.yml`, as JSON. Its fields override the project's settings for this build.
    #[serde(default)]
    pub config: Option<serde_json::Value>,
    /// Where the build ran: `ci`, `local-mac`, `local-linux` (the CLI detects it). Screenshots keep a baseline set
    /// per environment. Default: `ci` for CI builds, `local` for local ones.
    #[serde(default)]
    pub environment: Option<String>,
    /// Details for the UI: `{provider, job_url}` in CI, `{user, machine, dirty}` on a laptop.
    #[serde(default)]
    pub environment_info: Option<serde_json::Value>,
}

fn default_mode() -> String {
    "ci".to_string()
}
fn default_name() -> String {
    "default".to_string()
}
const fn default_shards() -> i32 {
    1
}

/// How a review was made besides its user, for "Approved by Claude Code for Ada": where it came from (`web`, `oauth`,
/// `personal_token` or `project_token`), the OAuth app, the agent that sent it and the token's name. A review in the web
/// app is `Via::default()`: a person, nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Via {
    pub source: &'static str,
    /// The OAuth app's name.
    pub client: Option<String>,
    /// The agent: an `X-Agent` header, or the MCP client's name and version.
    pub agent: Option<String>,
    /// The personal or project token's name.
    pub token: Option<String>,
}

impl Default for Via {
    fn default() -> Self {
        Self { source: "web", client: None, agent: None, token: None }
    }
}

/// The longest reason a build may give for having no snapshots on purpose.
pub const EMPTY_REASON_MAX: usize = 200;

/// Why a build that was sent no snapshots failed.
pub const EMPTY_BUILD: &str = "No snapshots were sent, so nothing was compared. Check the paths the upload was given \
                               (or visualci.yml's uploads), or finalize with --allow-empty when an empty build is on \
                               purpose.";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stats {
    pub total: usize,
    pub unchanged: usize,
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
    pub ignored: usize,
    pub failed: usize,
    pub pending: usize,
    /// The "visualci.yml" item, when the build's settings hide more than its base's. Not counted in `total`.
    #[serde(default)]
    pub config: usize,
}

impl Stats {
    /// Everything that needs review: changed, added and removed snapshots, and a config change.
    pub fn changes(&self) -> usize {
        self.changed + self.added + self.removed + self.config
    }
}

impl Model {
    /// # Errors
    /// `EntityNotFound` when there's no such build.
    pub async fn find_by_pid(db: &impl ConnectionTrait, pid: Uuid) -> ModelResult<Self> {
        Entity::find().filter(builds::Column::Pid.eq(pid)).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// # Errors
    /// `EntityNotFound` when there's no such build.
    pub async fn find_by_id(db: &impl ConnectionTrait, id: i64) -> ModelResult<Self> {
        Entity::find_by_id(id).one(db).await?.ok_or(ModelError::EntityNotFound)
    }

    /// # Errors
    /// `EntityNotFound` when there's no such build.
    pub async fn find_by_number(db: &impl ConnectionTrait, project_id: i64, number: i32) -> ModelResult<Self> {
        Entity::find()
            .filter(builds::Column::ProjectId.eq(project_id))
            .filter(builds::Column::Number.eq(number))
            .one(db)
            .await?
            .ok_or(ModelError::EntityNotFound)
    }

    /// The project's builds, newest first.
    ///
    /// # Errors
    /// On a database error.
    pub async fn recent(db: &impl ConnectionTrait, project_id: i64, limit: u64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .filter(builds::Column::ProjectId.eq(project_id))
            .order_by_desc(builds::Column::Id)
            .limit(limit)
            .all(db)
            .await?)
    }

    /// # Errors
    /// `Message` for invalid parameters.
    pub async fn create(
        db: &DatabaseConnection,
        project: &projects::Model,
        params: &CreateParams,
    ) -> ModelResult<Self> {
        if !["ci", "local"].contains(&params.mode.as_str()) {
            return Err(ModelError::Message("mode must be ci or local".into()));
        }
        if params.commit.is_empty() || params.branch.is_empty() {
            return Err(ModelError::Message("commit and branch are required".into()));
        }
        if !(1..=1000).contains(&params.shard_total) {
            return Err(ModelError::Message("shard_total must be 1 to 1000".into()));
        }
        let environment = params
            .environment
            .clone()
            .filter(|e| !e.is_empty())
            .unwrap_or_else(|| if params.mode == "ci" { "ci".into() } else { "local".into() });
        // A CI build's environment is ci and a local build's isn't, so a laptop's screenshots never land in CI's set.
        let local_env = environment == "local" || environment.starts_with("local-");
        if (params.mode == "local" && environment == "ci") || (params.mode == "ci" && local_env) {
            return Err(ModelError::Message(format!(
                "a {} build can't have environment {environment:?}: local builds can't use ci, and CI builds can't use \
                 a local environment",
                params.mode
            )));
        }
        if !super::baselines::valid_environment(&environment) {
            return Err(ModelError::Message(
                "environment must be lowercase letters, digits and dashes (ci, local-mac, local-linux)".into(),
            ));
        }
        let environment_info = match &params.environment_info {
            Some(v @ serde_json::Value::Object(_)) if v.to_string().len() <= 4096 => v.clone(),
            Some(serde_json::Value::Null) | None => serde_json::json!({}),
            Some(_) => return Err(ModelError::Message("environment_info must be an object under 4 KB".into())),
        };
        let config = match &params.config {
            Some(v) if !v.is_null() => Some(super::build_settings::validate_config(v).map_err(ModelError::Message)?),
            _ => None,
        };
        let txn = db.begin().await?;
        // Serialise numbering (and nonce lookups) per project.
        txn.execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT id FROM projects WHERE id = $1 FOR UPDATE",
            [project.id.into()],
        ))
        .await?;
        let row = txn
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT COALESCE(MAX(number), 0) + 1 AS next FROM builds WHERE project_id = $1",
                [project.id.into()],
            ))
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        if let Some(nonce) = &params.nonce {
            let existing = Entity::find()
                .filter(builds::Column::ProjectId.eq(project.id))
                .filter(builds::Column::Nonce.eq(nonce))
                .one(&txn)
                .await?;
            if let Some(existing) = existing {
                txn.commit().await?;
                return Ok(existing);
            }
        }
        let number: i32 = row.try_get("", "next")?;
        let build = ActiveModel {
            pid: Set(Uuid::new_v4()),
            project_id: Set(project.id),
            number: Set(number),
            name: Set(params.name.clone()),
            nonce: Set(params.nonce.clone()),
            commit_sha: Set(params.commit.clone()),
            branch: Set(params.branch.clone()),
            pr_number: Set(params.pr_number),
            parent_commits: Set(params.parent_commits.iter().take(200).cloned().collect()),
            mode: Set(params.mode.clone()),
            subset: Set(params.subset),
            shard_total: Set(params.shard_total),
            config: Set(config),
            environment: Set(environment),
            environment_info: Set(environment_info),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        txn.commit().await?;
        // Warnings the CLI can print when the build is created (a ci_mode the file can't loosen, a build from another
        // repository than the project's).
        let mut warnings = build.settings(project).config_warnings();
        if let Some(w) = repository_warning(project, &build) {
            warnings.push(w);
        }
        if warnings.is_empty() {
            return Ok(build);
        }
        let mut active = build.into_active_model();
        active.warnings = Set(serde_json::json!(warnings));
        Ok(active.update(db).await?)
    }

    /// Register snapshots. Returns each snapshot with whether its file must be uploaded.
    ///
    /// # Errors
    /// `Message` when the build no longer accepts snapshots or a snapshot is invalid.
    pub async fn register_snapshots(
        &self,
        db: &DatabaseConnection,
        project: &projects::Model,
        renderer_version: &str,
        params: &[SnapshotParams],
    ) -> ModelResult<Vec<snapshots::Registration>> {
        if self.state != "receiving" {
            return Err(ModelError::Message(format!(
                "build {} is {}, not receiving snapshots",
                self.number, self.state
            )));
        }
        let settings = self.settings(project);
        let mut out = Vec::with_capacity(params.len());
        for p in params {
            p.validate().map_err(ModelError::Message)?;
            out.push(snapshots::Model::register(db, self, &settings, renderer_version, p).await?);
        }
        Ok(out)
    }

    /// Compare some of the build's snapshots now, before it's finalized: a local run checks each test's snapshots
    /// as the test makes them. Snapshots whose files haven't arrived or whose PDFs are still rendering come back
    /// `pending`; ask again. Finalizing compares everything again, so these results are never the final word.
    ///
    /// # Errors
    /// On a database or storage error.
    pub async fn compare_now(
        &self,
        db: &DatabaseConnection,
        store: &BlobStore,
        renderer_version: &str,
        wanted: &[(String, String)],
    ) -> Result<Vec<snapshots::Model>> {
        let project = projects::Model::find_by_id(db, self.project_id).await?;
        if self.state == "receiving" {
            let org = organizations::Model::find_by_id(db, project.organization_id).await?;
            if org.out_of_credits_for(db, organizations::Spender::of(&project)).await? {
                return Err(Error::Message(format!(
                    "{} is out of VisualCI credits, so snapshots can't be compared: its billing page has the fix \
                     (the build's `blocked` says more)",
                    org.name
                )));
            }
        }
        let settings = self.settings(&project);
        let mut snapshots: Vec<snapshots::Model> = snapshots::Model::for_build(db, self.id)
            .await?
            .into_iter()
            .filter(|s| wanted.iter().any(|(n, p)| *n == s.name && *p == s.platform))
            .collect();
        if self.state != "receiving" {
            return Ok(snapshots);
        }
        let needed: Vec<String> =
            snapshots.iter().filter(|s| s.render_id.is_none()).filter_map(|s| s.source_blob.clone()).collect();
        let missing = blobs::Model::confirm_uploads(db, store, &needed).await?;
        let (resolved, _) = super::baselines::resolve(db, self, &project).await?;
        let mut out = Vec::with_capacity(snapshots.len());
        for mut snapshot in snapshots.drain(..) {
            if snapshot.source_blob.as_ref().is_some_and(|b| missing.contains(b)) {
                out.push(snapshot);
                continue;
            }
            if snapshot.kind == "document" {
                if snapshot.render_id.is_none() {
                    let blob = snapshot.source_blob.clone().unwrap_or_default();
                    let key = settings.renderer_key(snapshot.engine.as_deref(), renderer_version);
                    let render =
                        renders::Model::find_or_queue(db, self.project_id, &snapshot.source_fingerprint, &key, &blob)
                            .await?;
                    let mut active = snapshot.clone().into_active_model();
                    active.render_id = Set(Some(render.id));
                    snapshot = active.update(db).await?;
                }
                let render = renders::Model::find_by_id(db, snapshot.render_id.unwrap_or_default()).await?;
                match render.state.as_str() {
                    "done" => {}
                    "failed" => {
                        let error = format!("rendering failed: {}", render.error.unwrap_or_default());
                        out.push(snapshot.into_active_model().mark_failed(db, &error).await?);
                        continue;
                    }
                    _ => {
                        out.push(snapshot);
                        continue;
                    }
                }
            }
            let key = (snapshot.name.clone(), snapshot.platform.clone());
            let row = resolved.get(&key).and_then(|r| r.row.as_ref().map(|row| row.id));
            let base = match resolved.get(&key) {
                Some(r) => match redraw_base(db, &settings, renderer_version, &snapshot, &r.snapshot).await? {
                    Redraw::Ready(b) => Some(*b),
                    Redraw::Waiting => {
                        out.push(snapshot);
                        continue;
                    }
                },
                None => None,
            };
            let id = snapshot.id;
            match snapshot.clone().compare(db, store, &settings, base.as_ref()).await {
                Ok(compared) => {
                    set_baseline_id(db, compared.clone(), row).await?;
                    out.push(compared);
                }
                Err(e) => {
                    tracing::warn!(build = self.id, snapshot = id, error = %e, "comparing a snapshot early failed");
                    out.push(snapshot);
                }
            }
        }
        // Charge for what this did (snapshot checks, diffs, pages drawn); finalizing charges only the rest.
        self.charge(db).await?;
        Ok(out)
    }

    /// Let the build finish with no snapshots of its own, and say why ("inputs unchanged": the CI run skipped the
    /// suite's jobs). Its summary shows the reason and the build its baseline came from. Only while it's receiving.
    ///
    /// # Errors
    /// `Message` for a reason that's empty or longer than [`EMPTY_REASON_MAX`] characters.
    pub async fn allow_empty_because(self, db: &DatabaseConnection, reason: &str) -> ModelResult<Self> {
        let reason = reason.trim();
        if reason.is_empty() || reason.chars().count() > EMPTY_REASON_MAX {
            return Err(ModelError::Message(format!(
                "empty_reason must be 1 to {EMPTY_REASON_MAX} characters, like \"inputs unchanged\""
            )));
        }
        if self.state != "receiving" {
            return Ok(self);
        }
        let mut active = self.into_active_model();
        active.allow_empty = Set(true);
        active.empty_reason = Set(Some(reason.to_string()));
        Ok(active.update(db).await?)
    }

    /// Mark a shard finished. Returns the build, now `processing` when every shard has finished.
    ///
    /// # Errors
    /// `Message` for a shard outside the build.
    pub async fn finalize_shard(
        self,
        db: &DatabaseConnection,
        shard: Option<i32>,
        allow_empty: bool,
    ) -> ModelResult<Self> {
        if self.state != "receiving" {
            return Ok(self);
        }
        // Any shard can say the build may be empty.
        if allow_empty && !self.allow_empty {
            db.execute_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE builds SET allow_empty = true WHERE id = $1",
                [self.id.into()],
            ))
            .await?;
        }
        let shard = shard.unwrap_or(0);
        if shard < 0 || shard >= self.shard_total {
            return Err(ModelError::Message(format!("shard {shard} is outside 0..{}", self.shard_total)));
        }
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE builds SET shards_finalized = array_append(shards_finalized, $1), updated_at = now() \
                 WHERE id = $2 AND NOT ($1 = ANY(shards_finalized)) RETURNING cardinality(shards_finalized) AS done",
                [shard.into(), self.id.into()],
            ))
            .await?;
        let done: i32 = match row {
            Some(r) => r.try_get("", "done")?,
            None => self.shards_finalized.len() as i32,
        };
        let build = Self::find_by_id(db, self.id).await?;
        if done >= self.shard_total && build.state == "receiving" {
            let mut active = build.into_active_model();
            active.state = Set("processing".to_string());
            active.finalized_at = Set(Some(chrono::Utc::now().into()));
            return Ok(active.update(db).await?);
        }
        Ok(build)
    }

    /// The settings this build runs with: its `visualci.yml`, then the project's.
    pub fn settings<'a>(&self, project: &'a projects::Model) -> super::build_settings::BuildSettings<'a> {
        super::build_settings::BuildSettings::new(project, self)
    }

    pub fn stats(&self) -> Stats {
        serde_json::from_value(self.stats.clone()).unwrap_or_default()
    }

    /// Whether CI should treat the build as passing under the project's CI mode. `None` while it's still running or
    /// (in `wait` mode) waiting for review.
    pub fn passed(&self, ci_mode: &str) -> Option<bool> {
        if self.state == "failed" {
            return Some(false);
        }
        if self.state != "completed" {
            return None;
        }
        match self.conclusion.as_deref() {
            Some("failed") => Some(false),
            Some("unchanged") | None => Some(true),
            _ => match (ci_mode, self.review_state.as_str()) {
                (_, "approved" | "auto_approved") => Some(true),
                (_, "rejected") => Some(false),
                ("strict", _) => Some(false),
                ("wait", _) => None,
                _ => Some(true),
            },
        }
    }

    /// Hold the build's lock until the returned transaction ends: one worker (or one early comparison) works on a
    /// build at a time. Waits for whoever holds it. Two runs at once each deleted and re-inserted a snapshot's pages,
    /// which failed on duplicate keys.
    ///
    /// # Errors
    /// On a database error.
    pub async fn lock(db: &DatabaseConnection, build_id: i64) -> ModelResult<sea_orm::DatabaseTransaction> {
        let txn = db.begin().await?;
        txn.execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            // 1447249201 is "VCI1": a namespace for VisualCI's build locks.
            "SELECT pg_advisory_xact_lock(1447249201, ($1 % 2147483647)::int)",
            [build_id.into()],
        ))
        .await?;
        Ok(txn)
    }

    /// Process a finalized build as far as it can go: confirm uploads, queue renders, and once every render is done,
    /// compare and conclude. Returns whether the build concluded (false while renders are outstanding).
    ///
    /// # Errors
    /// On a database or storage error.
    pub async fn process(self, db: &DatabaseConnection, store: &BlobStore, renderer_version: &str) -> Result<bool> {
        if self.state != "processing" {
            return Ok(self.state == "completed");
        }
        let project = projects::Model::find_by_id(db, self.project_id).await?;
        let settings = self.settings(&project);
        // The "visualci.yml" item is worked out again below.
        snapshots::Entity::delete_many()
            .filter(snapshots::snapshots::Column::BuildId.eq(self.id))
            .filter(snapshots::snapshots::Column::Platform.eq(snapshots::CONFIG_PLATFORM))
            .exec(db)
            .await?;
        let mut snapshots = snapshots::Model::for_build(db, self.id).await?;

        // Confirm the uploads the build needs: sources of snapshots that have no render.
        let needed: Vec<String> = snapshots
            .iter()
            .filter(|s| s.render_id.is_none() && s.state != "removed")
            .filter_map(|s| s.source_blob.clone())
            .collect();
        let missing = blobs::Model::confirm_uploads(db, store, &needed).await?;

        let mut waiting = false;
        for snapshot in &mut snapshots {
            if snapshot.state == "failed" || snapshot.state == "removed" {
                continue;
            }
            let blob_missing = snapshot.source_blob.as_ref().is_some_and(|b| missing.contains(b));
            if snapshot.kind == "document" {
                if snapshot.render_id.is_none() {
                    if blob_missing {
                        *snapshot =
                            snapshot.clone().into_active_model().mark_failed(db, "the PDF was never uploaded").await?;
                        continue;
                    }
                    let blob = snapshot.source_blob.clone().unwrap_or_default();
                    let renderer_key = settings.renderer_key(snapshot.engine.as_deref(), renderer_version);
                    let render = renders::Model::find_or_queue(
                        db,
                        self.project_id,
                        &snapshot.source_fingerprint,
                        &renderer_key,
                        &blob,
                    )
                    .await?;
                    let mut active = snapshot.clone().into_active_model();
                    active.render_id = Set(Some(render.id));
                    *snapshot = active.update(db).await?;
                }
                let render = renders::Model::find_by_id(db, snapshot.render_id.unwrap_or_default()).await?;
                match render.state.as_str() {
                    "done" => {}
                    "failed" => {
                        let error = format!("rendering failed: {}", render.error.unwrap_or_default());
                        *snapshot = snapshot.clone().into_active_model().mark_failed(db, &error).await?;
                    }
                    _ => waiting = true,
                }
            } else if blob_missing {
                *snapshot = snapshot.clone().into_active_model().mark_failed(db, "the file was never uploaded").await?;
            }
        }
        if waiting {
            return Ok(false);
        }

        // Each snapshot's own baseline (see models::baselines), and the anchor build ("compared with #N").
        let (resolved, anchor) = super::baselines::resolve(db, &self, &project).await?;
        let base_build_id = anchor.as_ref().map(|a| a.id);
        let baseline_rows: HashMap<(String, String), i64> =
            resolved.iter().filter_map(|(k, r)| r.row.as_ref().map(|row| (k.clone(), row.id))).collect();
        let mut base_snapshots: HashMap<(String, String), snapshots::Model> =
            resolved.into_iter().map(|(key, r)| (key, r.snapshot)).collect();

        for snapshot in snapshots.iter().filter(|s| s.state != "failed") {
            let key = (snapshot.name.clone(), snapshot.platform.clone());
            if let Some(base) = base_snapshots.get(&key) {
                match redraw_base(db, &settings, renderer_version, snapshot, base).await? {
                    Redraw::Ready(b) => {
                        base_snapshots.insert(key, *b);
                    }
                    Redraw::Waiting => waiting = true,
                }
            }
        }
        if waiting {
            return Ok(false);
        }

        let mut seen = std::collections::HashSet::new();
        for snapshot in snapshots {
            seen.insert((snapshot.name.clone(), snapshot.platform.clone()));
            if snapshot.state == "failed" {
                continue;
            }
            let key = (snapshot.name.clone(), snapshot.platform.clone());
            let compared = snapshot.clone().compare(db, store, &settings, base_snapshots.get(&key)).await;
            match compared {
                Ok(compared) => {
                    set_baseline_id(db, compared, baseline_rows.get(&key).copied()).await?;
                }
                Err(e) => {
                    tracing::warn!(build = self.id, snapshot = snapshot.id, error = %e, "comparing snapshot failed");
                    snapshot.into_active_model().mark_failed(db, &format!("comparison failed: {e}")).await?;
                }
            }
        }
        // A build that sent group hashes: the groups that matched their baselines (or everything, when the whole
        // manifest matched) are carried forward like a subset build's missing snapshots (sc-8868).
        let carry = super::build_groups::carry(db, &self).await?;
        for ((name, platform), base_snapshot) in &base_snapshots {
            if seen.contains(&(name.clone(), platform.clone())) {
                continue;
            }
            if self.subset || carry.covers(name) {
                // A subset build (CI skipped the jobs whose inputs didn't change) carries the base's snapshot forward
                // unchanged, so the next build's base still has every snapshot.
                let carried = snapshots::ActiveModel {
                    pid: Set(Uuid::new_v4()),
                    build_id: Set(self.id),
                    name: Set(name.clone()),
                    platform: Set(platform.clone()),
                    kind: Set(base_snapshot.kind.clone()),
                    format: Set(base_snapshot.format.clone()),
                    source_fingerprint: Set(base_snapshot.source_fingerprint.clone()),
                    source_blob: Set(base_snapshot.source_blob.clone()),
                    render_id: Set(base_snapshot.render_id),
                    engine: Set(base_snapshot.engine.clone()),
                    ignore_rules: Set(base_snapshot.ignore_rules.clone()),
                    environment: Set(base_snapshot.environment.clone()),
                    threshold: Set(base_snapshot.threshold),
                    ignore_anti_aliasing: Set(base_snapshot.ignore_anti_aliasing),
                    meta: Set(base_snapshot.meta.clone()),
                    state: Set("pending".to_string()),
                    carried_forward: Set(true),
                    ..Default::default()
                };
                // A second run of this processing (the job retried, or run twice at once) finds the row there already.
                let inserted = snapshots::Entity::insert(carried)
                    .on_conflict(
                        sea_orm::sea_query::OnConflict::columns([
                            snapshots::snapshots::Column::BuildId,
                            snapshots::snapshots::Column::Name,
                            snapshots::snapshots::Column::Platform,
                        ])
                        .do_nothing()
                        .to_owned(),
                    )
                    .exec_without_returning(db)
                    .await?;
                if inserted == 0 {
                    continue;
                }
                let carried = snapshots::Entity::find()
                    .filter(snapshots::snapshots::Column::BuildId.eq(self.id))
                    .filter(snapshots::snapshots::Column::Name.eq(name.clone()))
                    .filter(snapshots::snapshots::Column::Platform.eq(platform.clone()))
                    .one(db)
                    .await?
                    .ok_or_else(|| Error::string("the carried snapshot wasn't saved"))?;
                if let Err(e) = carried.clone().compare(db, store, &settings, Some(base_snapshot)).await {
                    tracing::warn!(build = self.id, snapshot = carried.id, error = %e, "carrying a snapshot forward failed");
                    carried.into_active_model().mark_failed(db, &format!("comparison failed: {e}")).await?;
                }
            } else {
                let removed = snapshots::ActiveModel {
                    pid: Set(Uuid::new_v4()),
                    build_id: Set(self.id),
                    name: Set(name.clone()),
                    platform: Set(platform.clone()),
                    kind: Set(base_snapshot.kind.clone()),
                    source_fingerprint: Set(base_snapshot.source_fingerprint.clone()),
                    source_blob: Set(base_snapshot.source_blob.clone()),
                    render_id: Set(base_snapshot.render_id),
                    environment: Set(base_snapshot.environment.clone()),
                    state: Set("removed".to_string()),
                    base_snapshot_id: Set(Some(base_snapshot.id)),
                    baseline_id: Set(baseline_rows.get(&(name.clone(), platform.clone())).copied()),
                    ..Default::default()
                };
                snapshots::Entity::insert(removed)
                    .on_conflict(
                        sea_orm::sea_query::OnConflict::columns([
                            snapshots::snapshots::Column::BuildId,
                            snapshots::snapshots::Column::Name,
                            snapshots::snapshots::Column::Platform,
                        ])
                        .do_nothing()
                        .to_owned(),
                    )
                    .exec_without_returning(db)
                    .await?;
            }
        }

        // The file's settings: a loosening ci_mode it can't use, ignore rules that matched nothing, and whether they hide
        // more than the base build's (then the build gets a "visualci.yml" item to review).
        let mut warnings = settings.config_warnings();
        let names: Vec<String> = snapshots::Model::for_build(db, self.id).await?.into_iter().map(|s| s.name).collect();
        if settings.scoped_rules().0 == super::build_settings::Source::File {
            for rule in settings.unmatched_rules(names.iter().map(String::as_str)) {
                warnings.push(format!(
                    "The ignore rule for {:?} in visualci.yml matched no snapshot in this build. Globs match snapshot \
                     names as VisualCI shows them, without the root of the uploaded path.",
                    rule.snapshots
                ));
            }
        }
        // Compare the settings with the anchor's approved ones: when the anchor's own visualci.yml item wasn't
        // approved, with the settings that item was compared with.
        let base = match &anchor {
            Some(a) => Some(approved_settings_build(db, a.clone()).await?),
            None => None,
        };
        if let Some(base) = &base {
            let base_settings = base.settings(&project);
            if settings.hides_more_than(&base_settings) {
                let base_item = snapshots::Entity::find()
                    .filter(snapshots::snapshots::Column::BuildId.eq(base.id))
                    .filter(snapshots::snapshots::Column::Platform.eq(snapshots::CONFIG_PLATFORM))
                    .one(db)
                    .await?;
                snapshots::Model::record_config_change(
                    db,
                    self.id,
                    base.id,
                    base_item.map(|s| s.id),
                    &base_settings.review_settings(),
                    &settings.review_settings(),
                )
                .await?;
            }
        }

        // Changes made only of changes merged pull requests approved say so (a hint; `models::matching`). A failure
        // here costs the hint, never the build.
        if let Err(e) = super::matching::mark(db, store, &self).await {
            tracing::warn!(build = self.id, error = %e, "matching approved changes");
        }

        // A local run the expiry finished keeps saying so.
        let earlier: Vec<String> = serde_json::from_value(self.warnings.clone()).unwrap_or_default();
        if earlier.iter().any(|w| w == LOCAL_FINISHED) {
            warnings.push(LOCAL_FINISHED.to_string());
        }
        let has_base = !base_snapshots.is_empty();
        let mut active = self.into_active_model();
        active.warnings = Set(serde_json::json!(warnings));
        let build = active.update(db).await?.conclude(db, base_build_id, has_base).await?;
        if build.review_state == "auto_approved" {
            // Nothing to review (or the project's first build): its changes are the baselines now.
            let snapshots = snapshots::Model::for_build(db, build.id).await?;
            let changes: Vec<&snapshots::Model> = snapshots.iter().filter(|s| !s.is_config_item()).collect();
            super::baselines::record(db, &build, &changes, None, None, "auto").await?;
        }
        build.charge(db).await?;
        Ok(true)
    }

    /// Count snapshot states, set the conclusion and review state, and mark the build completed.
    async fn conclude(self, db: &DatabaseConnection, base_build_id: Option<i64>, has_base: bool) -> Result<Self> {
        let snapshots = snapshots::Model::for_build(db, self.id).await?;
        let stats = stats_of(&snapshots);
        // Snapshots this build was sent itself: not carried forward, not marked removed because it didn't send them, and
        // not the visualci.yml item. None means the upload found nothing, which mustn't pass as "unchanged".
        let sent = snapshots
            .iter()
            .filter(|s| !s.carried_forward && s.state != "removed" && s.platform != snapshots::CONFIG_PLATFORM)
            .count();
        let empty = sent == 0 && !self.allow_empty;
        let conclusion = if stats.failed > 0 || empty {
            "failed"
        } else if stats.changes() > 0 {
            "changes"
        } else {
            "unchanged"
        };
        // A local run's changes always wait for review, even in a project's first build: approving one sets the
        // baseline for its branch and environment.
        let review_state = match (self.mode.as_str(), conclusion, has_base) {
            (_, "failed", _) => "none",
            (_, "unchanged", _) | ("ci", _, false) => "auto_approved",
            _ => "pending",
        };
        let mut active = self.into_active_model();
        active.state = Set("completed".to_string());
        active.conclusion = Set(Some(conclusion.to_string()));
        active.review_state = Set(review_state.to_string());
        active.base_build_id = Set(base_build_id);
        active.stats = Set(serde_json::to_value(&stats).unwrap_or_default());
        active.completed_at = Set(Some(chrono::Utc::now().into()));
        active.error = Set(empty.then(|| EMPTY_BUILD.to_string()));
        Ok(active.update(db).await?)
    }

    /// Recount after a review action changed snapshot states (an ignored change, an accepted variant).
    ///
    /// # Errors
    /// On a database error.
    pub async fn recount(self, db: &DatabaseConnection) -> Result<Self> {
        let snapshots = snapshots::Model::for_build(db, self.id).await?;
        let stats = stats_of(&snapshots);
        let mut active = self.clone().into_active_model();
        active.stats = Set(serde_json::to_value(&stats).unwrap_or_default());
        if self.conclusion.as_deref() == Some("changes") && stats.changes() == 0 {
            active.conclusion = Set(Some("unchanged".to_string()));
            if self.review_state == "pending" {
                active.review_state = Set("auto_approved".to_string());
            }
        }
        Ok(active.update(db).await?)
    }

    /// Charge the organization for this build: every snapshot it sent (carried-forward snapshots weren't sent), the
    /// text and image diffs it computed, and the PDF pages it drew.
    /// Charges only what wasn't charged before (`/compare` charges as it goes; finalizing charges the rest), and
    /// records the total in `builds.charged`.
    pub(crate) async fn charge(&self, db: &DatabaseConnection) -> Result<()> {
        let project = projects::Model::find_by_id(db, self.project_id).await?;
        let fresh = Self::find_by_id(db, self.id).await?;
        let charged: Usage = serde_json::from_value(fresh.charged.clone()).unwrap_or_default();
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT \
                   (SELECT COUNT(*) FROM snapshots WHERE build_id = $1 AND NOT carried_forward AND state <> 'removed')::BIGINT AS checks, \
                   (SELECT COUNT(*) FROM snapshots WHERE build_id = $1 AND NOT carried_forward AND kind = 'text' AND state = 'changed')::BIGINT AS text_diffs, \
                   (SELECT COALESCE(SUM(jsonb_array_length(r.pages)), 0) FROM renders r \
                     WHERE r.id IN (SELECT render_id FROM snapshots WHERE build_id = $1) AND r.created_at >= $2)::BIGINT AS pages, \
                   (SELECT COUNT(DISTINCT d.id) FROM diffs d JOIN snapshot_pages p ON p.diff_id = d.id \
                     JOIN snapshots s ON s.id = p.snapshot_id WHERE s.build_id = $1 AND d.created_at >= $2)::BIGINT AS image_diffs",
                [self.id.into(), self.created_at.into()],
            ))
            .await?;
        let get = |name: &str| -> i64 { row.as_ref().and_then(|r| r.try_get("", name).ok()).unwrap_or(0) };
        let usage = Usage {
            snapshot_checks: get("checks"),
            text_diffs: get("text_diffs"),
            image_diffs: get("image_diffs"),
            rendered_pages: get("pages"),
            groups_checked: super::build_groups::checks(db, &fresh).await?,
        };
        let delta = Usage {
            snapshot_checks: (usage.snapshot_checks - charged.snapshot_checks).max(0),
            text_diffs: (usage.text_diffs - charged.text_diffs).max(0),
            image_diffs: (usage.image_diffs - charged.image_diffs).max(0),
            rendered_pages: (usage.rendered_pages - charged.rendered_pages).max(0),
            groups_checked: (usage.groups_checked - charged.groups_checked).max(0),
        };
        let amount = delta.credits();
        if amount > 0 {
            let reference = format!("build {}/{}: {}", project.slug, self.number, delta.describe());
            let spender = Some(organizations::Spender::of(&project));
            organizations::Model::spend(db, project.organization_id, amount, "build", Some(&reference), spender)
                .await?;
        }
        let total = Usage {
            snapshot_checks: usage.snapshot_checks.max(charged.snapshot_checks),
            text_diffs: usage.text_diffs.max(charged.text_diffs),
            image_diffs: usage.image_diffs.max(charged.image_diffs),
            rendered_pages: usage.rendered_pages.max(charged.rendered_pages),
            groups_checked: usage.groups_checked.max(charged.groups_checked),
        };
        let mut active = fresh.into_active_model();
        active.charged = Set(serde_json::to_value(total).unwrap_or_default());
        active.update(db).await?;
        Ok(())
    }

    /// Wait for a finalized build to finish comparing, so it can be reviewed straight after a run: an agent that
    /// approves as soon as its tests end shouldn't get an error while the last comparisons run.
    ///
    /// # Errors
    /// `Message` when the build isn't finalized, failed, or is still processing after `timeout`.
    pub async fn wait_until_reviewable(
        self,
        db: &DatabaseConnection,
        timeout: std::time::Duration,
    ) -> ModelResult<Self> {
        let deadline = std::time::Instant::now() + timeout;
        let mut build = self;
        loop {
            match build.state.as_str() {
                "completed" => return Ok(build),
                "receiving" => {
                    return Err(ModelError::Message(format!(
                        "build {} isn't finalized yet: run `visualci build finalize` first",
                        build.number
                    )));
                }
                "failed" => {
                    return Err(ModelError::Message(format!("build {} failed, so it can't be reviewed", build.number)));
                }
                _ if std::time::Instant::now() >= deadline => {
                    return Err(ModelError::Message(format!(
                        "build {} is still comparing; try again in a moment",
                        build.number
                    )));
                }
                _ => {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    build = Self::find_by_id(db, build.id).await?;
                }
            }
        }
    }

    /// Where the build ran, as someone outside the organization may see it on a public project: the CI provider and
    /// the links to the job and the repository, never a local run's user name or machine.
    pub fn environment_info_for(&self, member: bool) -> serde_json::Value {
        let info = self.environment_info.clone();
        if member {
            return info;
        }
        let keep = ["provider", "job_url", "repository_url"];
        match info {
            serde_json::Value::Object(map) => {
                serde_json::Value::Object(map.into_iter().filter(|(k, _)| keep.contains(&k.as_str())).collect())
            }
            _ => serde_json::Value::Null,
        }
    }

    /// Whether the build can be reviewed now (it has finished comparing).
    pub fn reviewable(&self) -> bool {
        self.state == "completed"
    }

    /// Approve or reject the build, or some of its snapshots (by id). Approving every change approves the build.
    ///
    /// # Errors
    /// `Message` when the build can't be reviewed.
    pub async fn review(
        self,
        db: &DatabaseConnection,
        user_id: Option<i64>,
        via: &Via,
        action: &str,
        snapshot_ids: Option<Vec<i64>>,
        note: Option<&str>,
    ) -> ModelResult<Self> {
        if self.state != "completed" {
            return Err(ModelError::Message("only completed builds can be reviewed".into()));
        }
        let verdict = match action {
            "approve" => "approved",
            "reject" => "rejected",
            _ => return Err(ModelError::Message("action must be approve or reject".into())),
        };
        let snapshots = snapshots::Model::for_build(db, self.id).await?;
        let targets: Vec<&snapshots::Model> = snapshots
            .iter()
            .filter(|s| s.is_change())
            .filter(|s| snapshot_ids.as_ref().is_none_or(|ids| ids.contains(&s.id)))
            .collect();
        // An open comment thread blocks approving its snapshot: someone asked something, and it needs an answer first.
        // Rejecting still works.
        if verdict == "approved" {
            let keys: Vec<(String, String)> = targets.iter().map(|s| (s.name.clone(), s.platform.clone())).collect();
            let open = super::comments::open_on(db, self.project_id, &self.branch, &keys).await?;
            if let Some(t) = open.first() {
                let line = super::comments::first_line(db, t.id).await?;
                let more =
                    if open.len() > 1 { format!(" (and {} more open threads)", open.len() - 1) } else { String::new() };
                let on = match t.build_id {
                    Some(id) if id != self.id => {
                        format!(" on build #{}", Self::find_by_id(db, id).await.map(|b| b.number).unwrap_or_default())
                    }
                    _ => String::new(),
                };
                return Err(ModelError::Message(format!(
                    "{} has an open comment thread{on} ({}): \"{line}\"{more}. Answer it and resolve it \
                     (resolve_comment) before approving, or reject.",
                    t.snapshot_name, t.pid
                )));
            }
        }
        for s in &targets {
            let mut active = (*s).clone().into_active_model();
            active.review = Set(Some(verdict.to_string()));
            active.update(db).await?;
        }
        let review = reviews::ActiveModel {
            build_id: Set(self.id),
            user_id: Set(user_id),
            action: Set(action.to_string()),
            snapshot_ids: Set(targets.iter().map(|s| s.id).collect()),
            client_name: Set(via.client.clone()),
            agent: Set(via.agent.clone()),
            source: Set(via.source.to_string()),
            token_name: Set(via.token.clone()),
            note: Set(note.map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(2000).collect())),
            ..Default::default()
        }
        .insert(db)
        .await?;
        let mut skipped = 0;
        if verdict == "approved" {
            // Each approved snapshot is a baseline for this branch (and environment, for screenshots) from now on.
            let fresh: Vec<&snapshots::Model> =
                targets.iter().filter(|s| s.review.as_deref() != Some("approved")).copied().collect();
            skipped = super::baselines::record(db, &self, &fresh, user_id, Some(review.id), "review").await?;
        } else {
            // Rejecting what was approved withdraws the baselines that approval made.
            let was_approved: Vec<&snapshots::Model> =
                targets.iter().filter(|s| s.review.as_deref() == Some("approved")).copied().collect();
            super::baselines::withdraw(db, &self, &was_approved).await?;
        }

        let snapshots = snapshots::Model::for_build(db, self.id).await?;
        let changes: Vec<&snapshots::Model> = snapshots.iter().filter(|s| s.is_change()).collect();
        let review_state = if changes.iter().any(|s| s.review.as_deref() == Some("rejected")) {
            "rejected"
        } else if changes.iter().all(|s| s.review.as_deref() == Some("approved")) {
            "approved"
        } else {
            "pending"
        };
        let mut warnings: Vec<String> = serde_json::from_value(self.warnings.clone()).unwrap_or_default();
        let note = "This build ran with uncommitted changes, so approving it set baselines for its own environment's \
                    screenshots only: approved documents and text weren't made baselines. Commit, run again and \
                    approve that build.";
        if skipped > 0 && !warnings.iter().any(|w| w == note) {
            warnings.push(note.to_string());
        }
        let mut active = self.into_active_model();
        active.review_state = Set(review_state.to_string());
        active.warnings = Set(serde_json::json!(warnings));
        Ok(active.update(db).await?)
    }

    /// Once this build is approved or rejected, the older pending builds it covers are superseded: the same project,
    /// build name and environment, finished, and on this build's history (their commit is among its ancestors). They
    /// leave "waiting for review", and their GitHub checks say which build covered them. Returns their ids, for those
    /// checks.
    ///
    /// # Errors
    /// On a database error.
    pub async fn supersede_older(&self, db: &DatabaseConnection) -> ModelResult<Vec<i64>> {
        self.supersede_older_in(db).await
    }

    /// `supersede_older`, on any connection (a transaction for `builds:supersede`).
    ///
    /// # Errors
    /// On a database error.
    pub async fn supersede_older_in(&self, db: &impl ConnectionTrait) -> ModelResult<Vec<i64>> {
        if !matches!(self.review_state.as_str(), "approved" | "rejected") {
            return Ok(Vec::new());
        }
        let rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE builds SET review_state = 'superseded', superseded_by_build_id = $1, updated_at = now() \
                 WHERE project_id = $2 AND name = $3 AND environment = $4 AND id < $1 AND state = 'completed' \
                   AND review_state = 'pending' AND commit_sha = ANY($5) \
                 RETURNING id",
                [
                    self.id.into(),
                    self.project_id.into(),
                    self.name.clone().into(),
                    self.environment.clone().into(),
                    self.parent_commits.clone().into(),
                ],
            ))
            .await?;
        Ok(rows.iter().filter_map(|r| r.try_get::<i64>("", "id").ok()).collect())
    }
}

/// The warning on a local build closed after `LOCAL_IDLE_DAYS` with no activity.
pub const LOCAL_IDLE: &str = "Closed without review: a local build, idle for 7 days.";
/// How long a local build waits for its own person's review before it leaves the waiting lists.
pub const LOCAL_IDLE_DAYS: i32 = 7;

impl Model {
    /// Whether this build waits for a review in `user`'s waiting lists (whoami, `list_builds` with
    /// `waiting_for_review`): a CI build's pending changes wait for everyone; a local build's only for the person whose
    /// run it was (never for a project token, `user` None).
    #[must_use]
    pub fn waits_for(&self, user: Option<i64>) -> bool {
        self.review_state == "pending" && (self.mode != "local" || (user.is_some() && self.created_by_user_id == user))
    }

    /// Record the person whose token made this build.
    ///
    /// # Errors
    /// On a database error.
    pub async fn set_creator(db: &impl ConnectionTrait, build_id: i64, user_id: i64) -> ModelResult<()> {
        db.execute_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE builds SET created_by_user_id = $2 WHERE id = $1",
            [build_id.into(), user_id.into()],
        ))
        .await?;
        Ok(())
    }

    /// Local builds still waiting for review with nothing happening to them (no review, comment or snapshot change)
    /// for `LOCAL_IDLE_DAYS`: they become `closed`, with the LOCAL_IDLE note, and leave the waiting lists. They stay in
    /// the build list; a new local run on the branch waits afresh. Returns their ids.
    ///
    /// # Errors
    /// On a database error.
    pub async fn close_idle_local(db: &impl ConnectionTrait) -> ModelResult<Vec<i64>> {
        let rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE builds b SET review_state = 'closed', warnings = b.warnings || jsonb_build_array($1::TEXT), \
                   updated_at = now() \
                 WHERE b.mode = 'local' AND b.review_state = 'pending' \
                   AND GREATEST(b.updated_at, \
                     COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at)) \
                     < now() - make_interval(days => $2) \
                 RETURNING b.id",
                [LOCAL_IDLE.into(), LOCAL_IDLE_DAYS.into()],
            ))
            .await?;
        Ok(rows.iter().filter_map(|r| r.try_get::<i64>("", "id").ok()).collect())
    }
}

/// The warning on a build that stopped waiting for review because its pull request was closed without merging.
pub const CLOSED_PULL_REQUEST: &str = "Closed without review: the pull request was closed without merging.";
/// The same, for a build whose branch was deleted.
pub const CLOSED_BRANCH_DELETED: &str = "Closed without review: the branch was deleted.";

impl Model {
    /// A pull request closed without merging (`why` "pull_request") or its branch deleted ("branch_deleted"): the
    /// branch's builds waiting for review in this project stop waiting. They become `closed`, leave the waiting lists
    /// and say why; their snapshots stay. Returns their ids, so their checks can say so.
    ///
    /// # Errors
    /// On a database error.
    pub async fn close_waiting(
        db: &impl ConnectionTrait,
        project_id: i64,
        branch: &str,
        why: &str,
    ) -> ModelResult<Vec<i64>> {
        let note = if why == "branch_deleted" { CLOSED_BRANCH_DELETED } else { CLOSED_PULL_REQUEST };
        let rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE builds SET review_state = 'closed', warnings = warnings || jsonb_build_array($3::TEXT), \
                   updated_at = now() \
                 WHERE project_id = $1 AND branch = $2 AND review_state = 'pending' RETURNING id",
                [project_id.into(), branch.into(), note.into()],
            ))
            .await?;
        Ok(rows.iter().filter_map(|r| r.try_get::<i64>("", "id").ok()).collect())
    }

    /// A closed pull request reopened: its branch's newest closed build waits for review again (older ones stay closed:
    /// the newest covers them). Returns its id.
    ///
    /// # Errors
    /// On a database error.
    pub async fn reopen_latest(db: &impl ConnectionTrait, project_id: i64, branch: &str) -> ModelResult<Option<i64>> {
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE builds SET review_state = 'pending', updated_at = now(), \
                   warnings = COALESCE((SELECT jsonb_agg(w) FROM jsonb_array_elements(warnings) w \
                     WHERE w #>> '{}' NOT IN ($3, $4)), '[]'::jsonb) \
                 WHERE id = (SELECT id FROM builds WHERE project_id = $1 AND branch = $2 AND review_state = 'closed' \
                   ORDER BY id DESC LIMIT 1) \
                 RETURNING id",
                [project_id.into(), branch.into(), CLOSED_PULL_REQUEST.into(), CLOSED_BRANCH_DELETED.into()],
            ))
            .await?;
        Ok(row.and_then(|r| r.try_get::<i64>("", "id").ok()))
    }
}

fn stats_of(snapshots: &[snapshots::Model]) -> Stats {
    let mut stats = Stats::default();
    for s in snapshots {
        if s.is_config_item() {
            stats.config += usize::from(s.is_change());
            continue;
        }
        stats.total += 1;
        match s.state.as_str() {
            "unchanged" => stats.unchanged += 1,
            "changed" => stats.changed += 1,
            "added" => stats.added += 1,
            "removed" => stats.removed += 1,
            "ignored" => stats.ignored += 1,
            "failed" => stats.failed += 1,
            _ => stats.pending += 1,
        }
    }
    stats
}

/// `error_code` of a build that wasn't compared because its organization had no credits left.
pub const OUT_OF_CREDITS: &str = "out_of_credits";

impl Model {
    /// While the build processes (each time its worker runs, as its renders finish): charge what it has used so far,
    /// and when that leaves its organization out of credits (after trying an automatic reload), stop it as at
    /// finalize, dropping the renders it queued that no other build waits on. Credits are only checked before a build
    /// starts otherwise, and one large build (thousands of PDF pages) could spend far past them. Charged work stays
    /// charged.
    ///
    /// # Errors
    /// On a database error.
    pub async fn charge_or_stop(self, ctx: &AppContext) -> Result<Self> {
        if self.state != "processing" {
            return Ok(self);
        }
        self.charge(&ctx.db).await?;
        let build = self.stop_if_out_of_credits(ctx).await?;
        if build.state == "failed" {
            ctx.db
                .execute_raw(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE renders SET state = 'failed', error = 'its build ran out of credits', updated_at = now() \
                     WHERE state = 'queued' AND id IN (SELECT render_id FROM snapshots WHERE build_id = $1) \
                       AND NOT EXISTS (SELECT 1 FROM snapshots s JOIN builds b ON b.id = s.build_id \
                         WHERE s.render_id = renders.id AND s.build_id <> $1 AND b.state IN ('receiving', 'processing'))",
                    [build.id.into()],
                ))
                .await?;
        }
        Ok(build)
    }

    /// Fail a build that's just been finalized when its organization is out of credits, after trying an automatic
    /// reload on Team.
    ///
    /// # Errors
    /// On a database error.
    pub async fn stop_if_out_of_credits(self, ctx: &AppContext) -> Result<Self> {
        let db = &ctx.db;
        if self.state != "processing" {
            return Ok(self);
        }
        let project = projects::Model::find_by_id(db, self.project_id).await?;
        let spender = organizations::Spender::of(&project);
        let mut org = organizations::Model::find_by_id(db, project.organization_id).await?;
        if !org.out_of_credits_for(db, spender).await? {
            return Ok(self);
        }
        crate::billing::reload_quietly(ctx, org.id).await;
        org = organizations::Model::find_by_id(db, org.id).await?;
        if !org.out_of_credits_for(db, spender).await? {
            return Ok(self);
        }
        let plan = org.plan();
        let what_now = if plan.credit_packs {
            "Buy a credit pack on the billing page, or raise the limit on automatic reloads."
        } else {
            "Upgrade to Team on the billing page, or wait for the allowance to renew on the 1st."
        };
        // Once a month per organization: its admins (or billing email) hear about it.
        let kind = crate::notify::Kind::OutOfCredits {
            plan: plan.name.to_string(),
            renews: crate::notify::renews_on(),
            packs: plan.credit_packs,
        };
        let key = format!("out_of_credits:{}:{}", org.id, crate::notify::month_key());
        if let Err(e) = crate::notify::queue(ctx, &kind, crate::notify::To::Billing(&org), None, &key).await {
            tracing::warn!(org_id = org.id, error = %e, "out-of-credits email");
        }
        let mut active = self.into_active_model();
        active.state = Set("failed".to_string());
        active.error_code = Set(Some(OUT_OF_CREDITS.to_string()));
        active.error = Set(Some(format!(
            "{} has used this month's {} credits on the {} plan and has no pack credits left, so this build wasn't \
             compared. {what_now}",
            org.name,
            organizations::thousands(plan.included_credits),
            plan.name
        )));
        Ok(active.update(db).await?)
    }
}

/// How long a build may wait for its next upload or shard before it's given up on.
pub const ABANDON_AFTER_MINUTES: i32 = 60;

/// The error an abandoned build carries.
pub const ABANDONED: &str = "Nothing arrived for this build for an hour, so VisualCI gave up on it: the CI job most \
likely stopped (or failed) before `visualci build finalize`. Re-run the job to send a new build.";

/// The warning on a local build that was finished for its run (`expire_abandoned`): local runs often end without
/// `visualci build finalize` (a test binary has no hook at exit), so that's not a failure.
pub const LOCAL_FINISHED: &str = "Local run, finished without `visualci build finalize`: nothing new arrived for an \
hour, so VisualCI compared what it had, as a subset (nothing counts as removed). `visualci test -- <command>` \
finalizes a run when it ends.";

/// What `expire_abandoned` did: CI builds it failed, and local builds it finished (now `processing`: the caller
/// queues their comparison).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Expired {
    pub failed: Vec<i64>,
    pub finished: Vec<i64>,
}

impl Model {
    /// Every build (of one project, or all) that's still receiving with nothing new for `ABANDON_AFTER_MINUTES`: no
    /// snapshot registered, no shard finalized, no change at all. A CI build fails (its job stopped before finalizing),
    /// with ABANDONED; a local build is finished as a subset of what arrived, with the LOCAL_FINISHED warning, since a
    /// local run often has nowhere to finalize. Returns their ids, so their checks can say so and the finished ones
    /// get compared (`workers::expire_abandoned`).
    ///
    /// # Errors
    /// On a database error.
    pub async fn expire_abandoned(db: &impl ConnectionTrait, project_id: Option<i64>) -> ModelResult<Expired> {
        let quiet = "b.state = 'receiving' AND ($2::BIGINT IS NULL OR b.project_id = $2) \
                     AND GREATEST(b.updated_at, \
                       COALESCE((SELECT MAX(s.updated_at) FROM snapshots s WHERE s.build_id = b.id), b.created_at)) \
                       < now() - make_interval(mins => $3)";
        let ids =
            |rows: Vec<sea_orm::QueryResult>| rows.iter().filter_map(|r| r.try_get::<i64>("", "id").ok()).collect();
        let failed = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                format!(
                    "UPDATE builds b SET state = 'failed', conclusion = 'failed', review_state = 'none', error = $1, \
                       completed_at = now(), updated_at = now() \
                     WHERE b.mode <> 'local' AND {quiet} RETURNING b.id"
                ),
                [ABANDONED.into(), project_id.into(), ABANDON_AFTER_MINUTES.into()],
            ))
            .await?;
        let finished = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                format!(
                    "UPDATE builds b SET state = 'processing', subset = true, allow_empty = true, \
                       warnings = b.warnings || jsonb_build_array($1::TEXT), finalized_at = now(), updated_at = now() \
                     WHERE b.mode = 'local' AND {quiet} RETURNING b.id"
                ),
                [LOCAL_FINISHED.into(), project_id.into(), ABANDON_AFTER_MINUTES.into()],
            ))
            .await?;
        Ok(Expired { failed: ids(failed), finished: ids(finished) })
    }
}

/// What one build used, before it's priced in credits.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub snapshot_checks: i64,
    pub text_diffs: i64,
    pub image_diffs: i64,
    pub rendered_pages: i64,
    /// Groups that matched their baselines (`models::build_groups`), or 1 for a whole-manifest match.
    pub groups_checked: i64,
}

impl Usage {
    #[must_use]
    pub fn credits(&self) -> i64 {
        self.snapshot_checks * CREDITS_PER_SNAPSHOT_CHECK
            + self.groups_checked * CREDITS_PER_GROUP_CHECK
            + self.text_diffs * CREDITS_PER_TEXT_DIFF
            + self.image_diffs * CREDITS_PER_IMAGE_DIFF
            + self.rendered_pages * CREDITS_PER_RENDERED_PAGE
    }

    /// "120 snapshots checked, 2 image diffs, 3 pages drawn", leaving out what's zero.
    #[must_use]
    pub fn describe(&self) -> String {
        let plural = |n: i64, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        let parts: Vec<String> = [
            (self.snapshot_checks, "snapshot checked", "snapshots checked"),
            (self.groups_checked, "group checked", "groups checked"),
            (self.text_diffs, "text diff", "text diffs"),
            (self.image_diffs, "image diff", "image diffs"),
            (self.rendered_pages, "page drawn", "pages drawn"),
        ]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| plural(n, one, many))
        .collect();
        parts.join(", ")
    }
}

/// A document's base, drawn the way the head is drawn.
enum Redraw {
    Ready(Box<snapshots::Model>),
    Waiting,
}

/// Documents compare with their base drawn the same way. When the head renders differently (its visualci.yml sets
/// another engine or DPI, or the renderer was upgraded), the base's PDF is drawn again with the head's settings, so
/// the comparison shows changes to the document rather than to the rendering. A base that can't be drawn again (its
/// file may be gone) compares with the render it has.
async fn redraw_base(
    db: &DatabaseConnection,
    settings: &super::build_settings::BuildSettings<'_>,
    renderer_version: &str,
    head: &snapshots::Model,
    base: &snapshots::Model,
) -> Result<Redraw> {
    if head.kind != "document" || base.kind != "document" {
        return Ok(Redraw::Ready(Box::new(base.clone())));
    }
    let head_key = settings.renderer_key(head.engine.as_deref(), renderer_version);
    let base_key = match base.render_id {
        Some(id) => renders::Model::find_by_id(db, id).await.ok().map(|r| r.renderer),
        None => None,
    };
    let Some(blob) = base.source_blob.clone() else { return Ok(Redraw::Ready(Box::new(base.clone()))) };
    if base_key.as_deref() == Some(head_key.as_str()) {
        return Ok(Redraw::Ready(Box::new(base.clone())));
    }
    let render =
        renders::Model::find_or_queue(db, settings.project.id, &base.source_fingerprint, &head_key, &blob).await?;
    Ok(match render.state.as_str() {
        "done" => {
            let mut redrawn = base.clone();
            redrawn.render_id = Some(render.id);
            Redraw::Ready(Box::new(redrawn))
        }
        "failed" => Redraw::Ready(Box::new(base.clone())),
        _ => Redraw::Waiting,
    })
}

/// Record which approval row a snapshot was compared with (for "approved locally by …").
async fn set_baseline_id(db: &DatabaseConnection, snapshot: snapshots::Model, row: Option<i64>) -> Result<()> {
    if snapshot.baseline_id != row {
        let mut active = snapshot.into_active_model();
        active.baseline_id = Set(row);
        active.update(db).await?;
    }
    Ok(())
}

/// The build whose settings count as approved for builds anchored on `build`: the build itself, unless its
/// "visualci.yml" item wasn't approved, in which case the build that item was compared with (and so on).
async fn approved_settings_build(db: &DatabaseConnection, mut build: Model) -> Result<Model> {
    for _ in 0..20 {
        let item = snapshots::Entity::find()
            .filter(snapshots::snapshots::Column::BuildId.eq(build.id))
            .filter(snapshots::snapshots::Column::Platform.eq(snapshots::CONFIG_PLATFORM))
            .one(db)
            .await?;
        let approved = matches!(build.review_state.as_str(), "approved" | "auto_approved");
        let Some(item) = item.filter(|i| !approved && i.review.as_deref() != Some("approved")) else {
            return Ok(build);
        };
        let Some(base_id) = item.meta.get("base_build_id").and_then(serde_json::Value::as_i64) else {
            return Ok(build);
        };
        build = Model::find_by_id(db, base_id).await?;
    }
    Ok(build)
}

/// A CI build whose repository (as its CI named it) isn't the one the project links to: usually a project token
/// copied into another repository's CI.
fn repository_warning(project: &super::projects::Model, build: &Model) -> Option<String> {
    let linked = crate::forge::Repository::of(project)?;
    let from = build.environment_info.get("repository_url")?.as_str()?;
    let seen = crate::forge::Repository::parse(from)?;
    (!seen.url.eq_ignore_ascii_case(&linked.url)).then(|| {
        format!(
            "this build came from {} but the project is linked to {}: check that the token belongs to this repository's project",
            seen.url, linked.url
        )
    })
}

#[cfg(test)]
mod usage_tests {
    use super::Usage;

    #[test]
    fn prices_each_kind_of_work() {
        let u = Usage { snapshot_checks: 100, text_diffs: 2, image_diffs: 3, rendered_pages: 4, groups_checked: 0 };
        assert_eq!(u.credits(), 100 + 2 * 5 + 3 * 10 + 4 * 20);
        assert_eq!(u.describe(), "100 snapshots checked, 2 text diffs, 3 image diffs, 4 pages drawn");
        let one = Usage { snapshot_checks: 1, ..Usage::default() };
        assert_eq!(one.describe(), "1 snapshot checked");
    }
}

#[cfg(test)]
mod pricing_in_the_docs {
    use super::{
        CREDITS_PER_GROUP_CHECK, CREDITS_PER_IMAGE_DIFF, CREDITS_PER_RENDERED_PAGE, CREDITS_PER_SNAPSHOT_CHECK,
        CREDITS_PER_TEXT_DIFF,
    };

    /// What llms.txt and the credits page say each thing costs is what builds charge (sc-8575).
    #[test]
    fn llms_txt_and_the_credits_page_state_the_charged_prices() {
        let llms = include_str!("../../frontend/content/llms-header.md");
        for line in [
            format!("{CREDITS_PER_SNAPSHOT_CHECK} per snapshot checked"),
            format!("{CREDITS_PER_TEXT_DIFF} per text diff"),
            format!("{CREDITS_PER_IMAGE_DIFF} per image diff"),
            format!("{CREDITS_PER_RENDERED_PAGE} per PDF page drawn"),
        ] {
            assert!(llms.contains(&line), "llms-header.md should say {line:?}");
        }
        let landing = include_str!("../../frontend/src/pages/Landing.tsx");
        let sentence = format!(
            "{CREDITS_PER_SNAPSHOT_CHECK} for each snapshot checked, {CREDITS_PER_TEXT_DIFF} for a text diff, \
             {CREDITS_PER_IMAGE_DIFF} for an image diff and {CREDITS_PER_RENDERED_PAGE} for a"
        );
        assert!(landing.contains(&sentence), "the landing page's pricing should say {sentence:?}");
        let page = include_str!("../../frontend/content/docs/reference/credits.md");
        for (work, credits) in [
            ("A snapshot checked", CREDITS_PER_SNAPSHOT_CHECK),
            ("A group of snapshots unchanged", CREDITS_PER_GROUP_CHECK),
            ("A text diff", CREDITS_PER_TEXT_DIFF),
            ("An image diff", CREDITS_PER_IMAGE_DIFF),
            ("A PDF page drawn", CREDITS_PER_RENDERED_PAGE),
        ] {
            let row =
                page.lines().find(|l| l.starts_with(&format!("| {work}"))).unwrap_or_else(|| panic!("no {work} row"));
            assert!(row.trim_end().ends_with(&format!("| {credits} |")), "credits.md: {row}");
        }
    }
}
