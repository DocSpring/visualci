//! Snapshots: one named item in a build (a document, an image or a text), and how it compares with its baseline.

use loco_rs::prelude::*;
use sea_orm::{DbBackend, Statement, sea_query::OnConflict};
use serde::Deserialize;
use visualci_core::{
    align::{PageOp, align_pages},
    snapshot_text::{self, Format, IgnoreRules},
};

pub use super::_entities::snapshots::{self, ActiveModel, Entity, Model};
use super::{
    _entities::{ignored_changes, snapshot_pages, variants},
    blobs,
    build_settings::BuildSettings,
    builds, diffs, projects,
    renders::{self, RenderPage},
    snapshot_pages::{self as pages, NewPage, Page},
};
use crate::blobstore::BlobStore;

impl ActiveModelBehavior for ActiveModel {}

pub const KINDS: &[&str] = &["document", "image", "text"];

/// The content types an image snapshot may have.
pub const IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/webp"];

/// The platform of the "visualci.yml" item a build gets when its settings hide more than its base build's. Clients
/// can't use it.
pub const CONFIG_PLATFORM: &str = "visualci";
pub const CONFIG_NAME: &str = "visualci.yml";

/// A snapshot as a client registers it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotParams {
    pub name: String,
    #[serde(default)]
    pub platform: String,
    pub kind: String,
    /// Documents: the PDF fingerprint. Images: the pixel fingerprint. Text: the SHA-256 of the text.
    pub fingerprint: String,
    /// SHA-256 of the file's bytes.
    pub sha256: String,
    #[serde(deserialize_with = "crate::lenient::number")]
    pub size: i64,
    pub content_type: String,
    #[serde(default, deserialize_with = "crate::lenient::optional")]
    pub threshold: Option<f64>,
    pub ignore_anti_aliasing: Option<bool>,
    /// Documents: the render engine (`pdfbox` or `mutool`), overriding the project's.
    pub engine: Option<String>,
    /// Text: `text`, `json` or `html`. Without it, the content type decides (`application/json`, `text/html`).
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub meta: serde_json::Value,
    /// Ignore rules set in the test, for this snapshot only: `{json_paths, text_patterns}`.
    #[serde(default)]
    pub ignore: Option<IgnoreRules>,
}

/// Part of the error for a snapshot name sent twice to one build with different content (the API answers 409).
pub const ALREADY_UPLOADED: &str = "already uploaded to this build";

impl SnapshotParams {
    /// # Errors
    /// A message for the client when a field is invalid.
    pub fn validate(&self) -> std::result::Result<(), String> {
        let hex64 = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        if self.name.trim().is_empty() || self.name.len() > 500 {
            return Err(format!("snapshot name must be 1 to 500 characters: {:?}", self.name));
        }
        if self.platform.len() > 200 {
            return Err(format!("{}: platform is too long", self.name));
        }
        if self.platform == CONFIG_PLATFORM {
            return Err(format!("{}: the platform {CONFIG_PLATFORM:?} is reserved", self.name));
        }
        if !KINDS.contains(&self.kind.as_str()) {
            return Err(format!("{}: kind must be one of {KINDS:?}", self.name));
        }
        // Images are served back (the gallery, on the app's own origin): only image types, never one a browser would
        // run.
        if self.kind == "image" && !IMAGE_TYPES.contains(&self.content_type.as_str()) {
            return Err(format!("{}: an image's content_type must be one of {IMAGE_TYPES:?}", self.name));
        }
        if self.size <= 0 || u64::try_from(self.size).is_ok_and(|s| s > crate::blobstore::MAX_BLOB_BYTES) {
            return Err(format!(
                "{}: size must be between 1 and {} bytes",
                self.name,
                crate::blobstore::MAX_BLOB_BYTES
            ));
        }
        if !hex64(&self.sha256) || !hex64(&self.fingerprint) {
            return Err(format!("{}: sha256 and fingerprint must be hex SHA-256 digests", self.name));
        }
        if let Some(e) = &self.engine
            && !["pdfbox", "mutool"].contains(&e.as_str())
        {
            return Err(format!("{}: engine must be pdfbox or mutool", self.name));
        }
        if let Some(t) = self.threshold
            && !(0.0..=1.0).contains(&t)
        {
            return Err(format!("{}: threshold must be between 0 and 1", self.name));
        }
        if let Some(f) = &self.format
            && Format::parse(f).is_none()
        {
            return Err(format!("{}: format must be one of {:?}", self.name, Format::ALL));
        }
        if let Some(rules) = &self.ignore {
            super::build_settings::validate_own_rules(rules).map_err(|e| format!("{}: ignore: {e}", self.name))?;
        }
        Ok(())
    }

    /// A text snapshot's format: the explicit one, else from the content type, else from the name's extension.
    pub fn text_format(&self) -> Option<Format> {
        (self.kind == "text")
            .then(|| Format::detect(self.format.as_deref(), Some(&self.content_type), Some(&self.name)))
    }
}

/// What a client must do for a registered snapshot.
pub struct Registration {
    pub snapshot: Model,
    /// Upload the file: its blob isn't stored yet and no render of it exists.
    pub needs_upload: bool,
}

impl Model {
    /// # Errors
    /// On a database error.
    pub async fn for_build(db: &impl ConnectionTrait, build_id: i64) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .from_raw_sql(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT * FROM effective_snapshots WHERE build_id = $1 ORDER BY name, platform",
                [build_id.into()],
            ))
            .all(db)
            .await?)
    }

    /// A build's snapshot by pid: one of its own, or one it reads from another build (`effective_snapshots`).
    ///
    /// # Errors
    /// `EntityNotFound` when the build has no such snapshot.
    pub async fn find_in_build(db: &impl ConnectionTrait, build_id: i64, pid: Uuid) -> ModelResult<Self> {
        Entity::find()
            .from_raw_sql(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT * FROM effective_snapshots WHERE build_id = $1 AND pid = $2",
                [build_id.into(), pid.into()],
            ))
            .one(db)
            .await?
            .ok_or(ModelError::EntityNotFound)
    }

    /// The snapshots of several builds (`effective_snapshots`), all of them or only one name and platform's.
    ///
    /// # Errors
    /// On a database error.
    pub async fn in_builds(
        db: &impl ConnectionTrait,
        build_ids: &[i64],
        only: Option<(&str, &str)>,
    ) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .from_raw_sql(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT * FROM effective_snapshots WHERE build_id = ANY($1) \
                   AND ($2::TEXT IS NULL OR (name = $2 AND platform = $3)) ORDER BY build_id, name, platform",
                [
                    build_ids.to_vec().into(),
                    only.map(|(n, _)| n.to_string()).into(),
                    only.map(|(_, p)| p.to_string()).into(),
                ],
            ))
            .all(db)
            .await?)
    }

    /// A build's snapshots with this name, on every platform ([`Self::find_in_build`]).
    ///
    /// # Errors
    /// On a database error.
    pub async fn named_in_build(db: &impl ConnectionTrait, build_id: i64, name: &str) -> ModelResult<Vec<Self>> {
        Ok(Entity::find()
            .from_raw_sql(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT * FROM effective_snapshots WHERE build_id = $1 AND name = $2 ORDER BY platform",
                [build_id.into(), name.into()],
            ))
            .all(db)
            .await?)
    }

    /// Record a snapshot in a build (replacing one with the same name and platform) and say whether its file must be
    /// uploaded.
    ///
    /// # Errors
    /// On a database error.
    pub async fn register(
        db: &DatabaseConnection,
        build: &builds::Model,
        settings: &BuildSettings<'_>,
        renderer_version: &str,
        params: &SnapshotParams,
    ) -> ModelResult<Registration> {
        // The same name twice in one build: the same file again is a retry (a CI job run again) and fine; other
        // content is a naming bug in the suite (two jobs or shards sending one name), so it's refused, not overwritten.
        let earlier = Entity::find()
            .filter(snapshots::Column::BuildId.eq(build.id))
            .filter(snapshots::Column::Name.eq(params.name.clone()))
            .filter(snapshots::Column::Platform.eq(params.platform.clone()))
            .one(db)
            .await?;
        if let Some(e) = earlier
            && !e.carried_forward
            && e.source_blob.as_deref() != Some(params.sha256.as_str())
        {
            let platform = if params.platform.is_empty() { String::new() } else { format!(" ({})", params.platform) };
            return Err(ModelError::Message(format!(
                "{}{platform} was {ALREADY_UPLOADED} with other content: snapshot names must be unique across a \
                 build's jobs and shards",
                params.name
            )));
        }
        let renderer_key = settings.renderer_key(params.engine.as_deref(), renderer_version);
        let render = if params.kind == "document" {
            renders::Model::find_usable(db, build.project_id, &params.fingerprint, &renderer_key).await?
        } else {
            None
        };
        let blob = blobs::Model::register(db, &params.sha256, params.size, &params.content_type).await?;
        let needs_upload = render.is_none() && !blob.is_uploaded();

        Entity::insert(ActiveModel {
            pid: Set(Uuid::new_v4()),
            build_id: Set(build.id),
            name: Set(params.name.clone()),
            platform: Set(params.platform.clone()),
            kind: Set(params.kind.clone()),
            format: Set(params.text_format().map(|f| f.as_str().to_string())),
            source_fingerprint: Set(params.fingerprint.clone()),
            source_blob: Set(Some(params.sha256.clone())),
            render_id: Set(render.as_ref().map(|r| r.id)),
            engine: Set(params.engine.clone()),
            threshold: Set(params.threshold),
            ignore_anti_aliasing: Set(params.ignore_anti_aliasing),
            meta: Set(if params.meta.is_null() { serde_json::json!({}) } else { params.meta.clone() }),
            ignore_rules: Set(serde_json::to_value(params.ignore.clone().unwrap_or_default()).unwrap_or_default()),
            environment: Set(super::baselines::environment_for(&params.kind, &build.environment)),
            state: Set("pending".to_string()),
            matched_environment: Set(None),
            baseline_id: Set(None),
            ..Default::default()
        })
        .on_conflict(
            OnConflict::columns([snapshots::Column::BuildId, snapshots::Column::Name, snapshots::Column::Platform])
                .update_columns([
                    snapshots::Column::Kind,
                    snapshots::Column::Format,
                    snapshots::Column::SourceFingerprint,
                    snapshots::Column::SourceBlob,
                    snapshots::Column::RenderId,
                    snapshots::Column::Engine,
                    snapshots::Column::Threshold,
                    snapshots::Column::IgnoreAntiAliasing,
                    snapshots::Column::Meta,
                    snapshots::Column::IgnoreRules,
                    snapshots::Column::Environment,
                    snapshots::Column::State,
                    snapshots::Column::MatchedEnvironment,
                    snapshots::Column::BaselineId,
                ])
                .to_owned(),
        )
        .exec_without_returning(db)
        .await?;
        let snapshot = Entity::find()
            .filter(snapshots::Column::BuildId.eq(build.id))
            .filter(snapshots::Column::Name.eq(&params.name))
            .filter(snapshots::Column::Platform.eq(&params.platform))
            .one(db)
            .await?
            .ok_or(ModelError::EntityNotFound)?;
        Ok(Registration { snapshot, needs_upload })
    }

    /// The snapshot's pages: a document's rendered pages, or an image or a text as a single page.
    ///
    /// # Errors
    /// When a render or blob is missing.
    pub async fn pages(&self, db: &DatabaseConnection, store: &BlobStore) -> Result<Vec<RenderPage>> {
        match self.kind.as_str() {
            "document" => {
                let render_id = self.render_id.ok_or_else(|| Error::string("document without a render"))?;
                Ok(renders::with_text(db, renders::Model::find_by_id(db, render_id).await?.pages()).await?)
            }
            "image" => {
                let sha = self.source_blob.clone().ok_or_else(|| Error::string("image without a blob"))?;
                let blob = blobs::Model::find(db, &sha).await?.ok_or_else(|| Error::string("image blob missing"))?;
                let (fingerprint, width, height) = blob.image_info(db, store).await?;
                Ok(vec![RenderPage {
                    image: sha,
                    image_fingerprint: fingerprint.clone(),
                    fingerprint,
                    width,
                    height,
                    text_sha: String::new(),
                    text: String::new(),
                }])
            }
            _ => {
                let sha = self.source_blob.clone().ok_or_else(|| Error::string("text without a blob"))?;
                let text = String::from_utf8_lossy(&store.get(&sha).await?).into_owned();
                Ok(vec![RenderPage {
                    image: String::new(),
                    image_fingerprint: String::new(),
                    fingerprint: self.source_fingerprint.clone(),
                    width: 0,
                    height: 0,
                    text_sha: String::new(),
                    text,
                }])
            }
        }
    }

    /// Compare with the baseline snapshot (or record it as added), storing its pages unless every one is the same as
    /// the base's (`snapshot_pages::plain_unchanged`). Sets the snapshot's state.
    ///
    /// # Errors
    /// When a page can't be loaded or diffed.
    pub async fn compare(
        self,
        db: &DatabaseConnection,
        store: &BlobStore,
        settings: &BuildSettings<'_>,
        base: Option<&Self>,
    ) -> Result<Self> {
        let project = settings.project;
        snapshot_pages::Entity::delete_many().filter(snapshot_pages::Column::SnapshotId.eq(self.id)).exec(db).await?;
        // Text is compared in the head's format, base and head alike, after the head's ignore rules (its build's file
        // or the project's, and the test's own).
        let rules = settings.compiled_rules(&self);
        let format = self.text_format();
        let normalize = |mut pages: Vec<RenderPage>| {
            if let Some(format) = format {
                for p in &mut pages {
                    p.text = snapshot_text::normalize(format, &p.text, &rules).text;
                }
            }
            pages
        };
        let head_pages = normalize(self.pages(db, store).await?);
        let mut rows = Vec::new();

        let Some(base) = base else {
            for (i, page) in head_pages.iter().enumerate() {
                rows.push(page_row(i, "inserted", "changed", Some((i, page)), None, None));
            }
            store_pages(db, self.id, rows).await?;
            return set_state(db, self, "added", None).await;
        };

        let base_pages = if base.kind == self.kind {
            normalize(base.pages(db, store).await?)
        } else {
            base.pages(db, store).await?
        };
        let fp = |pages: &[RenderPage]| pages.iter().map(|p| p.fingerprint.clone()).collect::<Vec<_>>();
        let text = |pages: &[RenderPage]| pages.iter().map(|p| p.text.clone()).collect::<Vec<_>>();
        let (base_text, head_text) = (text(&base_pages), text(&head_pages));
        let has_text = base_text.iter().chain(&head_text).any(|t| !t.is_empty());
        let ops = align_pages(
            &fp(&base_pages),
            &fp(&head_pages),
            has_text.then_some(base_text.as_slice()),
            has_text.then_some(head_text.as_slice()),
        );

        let options = settings.diff_options(&self);
        let (mut changed, mut ignored) = (false, false);
        let mut matched_environment: Option<String> = None;
        for (position, op) in ops.iter().enumerate() {
            let row = match *op {
                PageOp::Unchanged { base: b, head: h } => page_row(
                    position,
                    "unchanged",
                    "unchanged",
                    Some((h, &head_pages[h])),
                    Some((b, &base_pages[b])),
                    None,
                ),
                PageOp::Inserted { head: h } => {
                    changed = true;
                    page_row(position, "inserted", "changed", Some((h, &head_pages[h])), None, None)
                }
                PageOp::Removed { base: b } => {
                    changed = true;
                    page_row(position, "removed", "changed", None, Some((b, &base_pages[b])), None)
                }
                PageOp::Changed { base: b, head: h } => {
                    let (bp, hp) = (&base_pages[b], &head_pages[h]);
                    let (state, diff_id, matched) = self.page_state(db, store, project, h, bp, hp, options).await?;
                    if matched.is_some() {
                        matched_environment = matched;
                    }
                    match state {
                        "changed" => changed = true,
                        "ignored" => ignored = true,
                        _ => {}
                    }
                    page_row(position, "changed", state, Some((h, hp)), Some((b, bp)), diff_id)
                }
            };
            rows.push(row);
        }
        if !pages::plain_unchanged(&rows) {
            store_pages(db, self.id, rows).await?;
        }
        let state = if changed {
            "changed"
        } else if ignored {
            "ignored"
        } else {
            "unchanged"
        };
        let mut snapshot = self;
        // "matched local-mac": it passed on another environment's approved image, not its own baseline.
        let matched_environment = if changed { None } else { matched_environment };
        if snapshot.matched_environment != matched_environment {
            let mut active = snapshot.into_active_model();
            active.matched_environment = Set(matched_environment);
            snapshot = active.update(db).await?;
        }
        set_state(db, snapshot, state, Some(base.id)).await
    }

    /// The state of a page whose fingerprint changed: identical pixels, an accepted variant, an image approved
    /// before, within the threshold, an ignored change, or a change.
    #[allow(clippy::too_many_arguments)]
    async fn page_state(
        &self,
        db: &DatabaseConnection,
        store: &BlobStore,
        project: &projects::Model,
        head_index: usize,
        base: &RenderPage,
        head: &RenderPage,
        options: visualci_core::diff::DiffOptions,
    ) -> Result<(&'static str, Option<i64>, Option<String>)> {
        if self.kind == "text" {
            if base.text == head.text {
                return Ok(("unchanged", None, None));
            }
            // Exactly this text was approved for this snapshot elsewhere in the project (a squash-merged pull
            // request's branch): it passes, as an image would.
            let approved = db
                .query_one_raw(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!(
                        "SELECT 1 AS found FROM baselines bl JOIN snapshots s ON s.id = bl.snapshot_id \
                         WHERE bl.project_id = $1 AND bl.name = $2 AND bl.platform = $3 AND s.source_fingerprint = $4 \
                           AND {CURRENT_ROW} LIMIT 1"
                    ),
                    [
                        project.id.into(),
                        self.name.clone().into(),
                        self.platform.clone().into(),
                        self.source_fingerprint.clone().into(),
                        self.build_id.into(),
                    ],
                ))
                .await?;
            return Ok((if approved.is_some() { "variant" } else { "changed" }, None, None));
        }
        if base.image == head.image
            || (!head.image_fingerprint.is_empty() && base.image_fingerprint == head.image_fingerprint)
        {
            return Ok(("unchanged", None, None));
        }
        let is_variant = variants::Entity::find()
            .filter(variants::Column::ProjectId.eq(project.id))
            .filter(variants::Column::Name.eq(&self.name))
            .filter(variants::Column::Platform.eq(&self.platform))
            .filter(variants::Column::PageIndex.eq(head_index as i32))
            .filter(variants::Column::Image.eq(&head.image))
            .one(db)
            .await?
            .is_some();
        if is_variant {
            return Ok(("variant", None, None));
        }
        if let Some(env) = approved_before(db, project.id, self, &head.image).await? {
            let other = (env != self.environment).then_some(env);
            return Ok(("variant", None, other));
        }
        let diff = diffs::Model::find_or_compute(db, store, &base.image, &head.image, options).await?;
        if !diff.is_change() {
            return Ok(("within_threshold", Some(diff.id), None));
        }
        if let Some(fingerprint) = &diff.fingerprint {
            let is_ignored = ignored_changes::Entity::find()
                .filter(ignored_changes::Column::ProjectId.eq(project.id))
                .filter(ignored_changes::Column::Name.eq(&self.name))
                .filter(ignored_changes::Column::Platform.eq(&self.platform))
                .filter(ignored_changes::Column::Fingerprint.eq(fingerprint))
                .one(db)
                .await?
                .is_some();
            if is_ignored {
                return Ok(("ignored", Some(diff.id), None));
            }
        }
        Ok(("changed", Some(diff.id), None))
    }

    /// A text snapshot's format (`None` for documents and images). Snapshots stored before formats existed are plain
    /// text.
    pub fn text_format(&self) -> Option<Format> {
        (self.kind == "text").then(|| self.format.as_deref().and_then(Format::parse).unwrap_or(Format::Text))
    }

    /// Whether this is the build's "visualci.yml" item (its settings changed in a way that could hide changes).
    pub fn is_config_item(&self) -> bool {
        self.platform == CONFIG_PLATFORM
    }

    /// Add the "visualci.yml" item to a build: a changed text snapshot whose diff is the settings that decide what
    /// counts as a change, base against head. It's reviewed like any change, so loosened rules can't pass unseen.
    ///
    /// # Errors
    /// On a database error.
    pub async fn record_config_change(
        db: &DatabaseConnection,
        build_id: i64,
        base_build_id: i64,
        base_id: Option<i64>,
        base: &serde_json::Value,
        head: &serde_json::Value,
    ) -> Result<Self> {
        let text =
            |v: &serde_json::Value| snapshot_text::normalize(Format::Json, &v.to_string(), &Default::default()).text;
        let (base_text, head_text) = (text(base), text(head));
        let page = |t: &str| RenderPage {
            image: String::new(),
            image_fingerprint: String::new(),
            fingerprint: visualci_core::sha256_hex(t.as_bytes()),
            width: 0,
            height: 0,
            text_sha: String::new(),
            text: t.to_string(),
        };
        let snapshot = ActiveModel {
            pid: Set(Uuid::new_v4()),
            build_id: Set(build_id),
            name: Set(CONFIG_NAME.to_string()),
            platform: Set(CONFIG_PLATFORM.to_string()),
            kind: Set("text".to_string()),
            format: Set(Some("json".to_string())),
            source_fingerprint: Set(visualci_core::sha256_hex(head_text.as_bytes())),
            meta: Set(serde_json::json!({ "config": true, "base_build_id": base_build_id })),
            state: Set("changed".to_string()),
            base_snapshot_id: Set(base_id),
            ..Default::default()
        }
        .insert(db)
        .await?;
        let (b, h) = (page(&base_text), page(&head_text));
        store_pages(db, snapshot.id, vec![page_row(0, "changed", "changed", Some((0, &h)), Some((0, &b)), None)]).await?;
        Ok(snapshot)
    }

    /// Ignore rules set in the test for this snapshot.
    pub fn own_ignore_rules(&self) -> IgnoreRules {
        serde_json::from_value(self.ignore_rules.clone()).unwrap_or_default()
    }

    /// Whether this snapshot's state needs a person to look at it.
    pub fn is_change(&self) -> bool {
        matches!(self.state.as_str(), "changed" | "added" | "removed")
    }

    /// The snapshots a review's `only` picks in a build: `added` (new snapshots) or `changed` (changed ones, not
    /// added or removed). The build's visualci.yml change is never picked: it's reviewed on its own.
    ///
    /// # Errors
    /// When `only` is something else, when the build has no such snapshots, or on a database error.
    pub async fn picked_by(db: &DatabaseConnection, build_id: i64, only: &str) -> ModelResult<Vec<i64>> {
        if !matches!(only, "added" | "changed" | "matching") {
            return Err(ModelError::Message(format!("only must be added, changed or matching, not {only:?}")));
        }
        let ids: Vec<i64> = Self::for_build(db, build_id)
            .await?
            .into_iter()
            .filter(|s| !s.is_config_item())
            .filter(|s| {
                if only == "matching" { s.state == "changed" && s.matches_build_id.is_some() } else { s.state == only }
            })
            .map(|s| s.id)
            .collect();
        if ids.is_empty() {
            return Err(ModelError::Message(if only == "matching" {
                "this build has no changes that match another pull request's approved change".to_string()
            } else {
                format!("this build has no {only} snapshots")
            }));
        }
        Ok(ids)
    }

    /// The snapshots of this build that look flaky, by name and platform: over the newest builds of its suite on its
    /// branch, up to this one ([`FLAKY_WINDOW`]), the snapshot's content changed at least three times and came back
    /// to a version it had before (A, B, A, B). Commits on one branch rarely flip a page back and forth, so this
    /// usually means something that differs from run to run: the time, an animation, a font that loads late. Only a
    /// hint for whoever reviews: nothing is ignored or approved because of it.
    ///
    /// # Errors
    /// On a database error.
    pub async fn flaky_in(
        db: &DatabaseConnection,
        build: &builds::Model,
    ) -> ModelResult<std::collections::HashSet<(String, String)>> {
        use super::_entities::builds as b;
        let recent: Vec<i64> = b::Entity::find()
            .select_only()
            .column(b::Column::Id)
            .filter(b::Column::ProjectId.eq(build.project_id))
            .filter(b::Column::Name.eq(&build.name))
            .filter(b::Column::Branch.eq(&build.branch))
            .filter(b::Column::Id.lte(build.id))
            .order_by_desc(b::Column::Id)
            .limit(FLAKY_WINDOW)
            .into_tuple()
            .all(db)
            .await?;
        // Three changes need at least four builds.
        if recent.len() < 4 {
            return Ok(std::collections::HashSet::new());
        }
        let rows = Self::in_builds(db, &recent, None).await?;
        let mut history: std::collections::HashMap<(String, String), Vec<String>> = std::collections::HashMap::new();
        for s in rows.into_iter().filter(|s| !s.source_fingerprint.is_empty()) {
            history.entry((s.name, s.platform)).or_default().push(s.source_fingerprint);
        }
        Ok(history.into_iter().filter(|(_, versions)| flips(versions)).map(|(key, _)| key).collect())
    }
}

/// How many of a branch's newest builds the flaky hint looks at.
pub const FLAKY_WINDOW: u64 = 8;

/// Whether a run of versions, oldest first, changed at least three times and came back to an earlier version.
fn flips(versions: &[String]) -> bool {
    let changes = versions.windows(2).filter(|w| w[0] != w[1]).count();
    let returned =
        versions.iter().enumerate().skip(1).any(|(i, v)| versions[i - 1] != *v && versions[..i - 1].contains(v));
    changes >= 3 && returned
}

#[cfg(test)]
mod flaky_tests {
    use super::flips;

    fn run(s: &str) -> Vec<String> {
        s.chars().map(String::from).collect()
    }

    #[test]
    fn flipping_back_and_forth_is_flaky() {
        assert!(flips(&run("ABAB")));
        assert!(flips(&run("AABBAAB")));
        assert!(flips(&run("ABCA")));
    }

    #[test]
    fn steady_changes_and_one_revert_are_not() {
        assert!(!flips(&run("AAAA")));
        assert!(!flips(&run("ABCD")), "changed every build but never came back");
        assert!(!flips(&run("ABA")), "one revert is two changes");
        assert!(!flips(&run("AABBA")), "a change and its revert");
    }
}

/// Conditions on a baseline row `bl` for exact-match passes: the same suite as the snapshot's build ($5), a CI
/// approval or one from the build's own branch (local approvals count on their own branch only), and not superseded
/// by a later approval of the same snapshot on the same branch and environment. (Rejected approvals are deleted.)
const CURRENT_ROW: &str = "bl.build_name = (SELECT name FROM builds WHERE id = $5) \
     AND (bl.mode = 'ci' OR bl.branch = (SELECT branch FROM builds WHERE id = $5)) \
     AND NOT EXISTS (SELECT 1 FROM baselines b2 WHERE b2.project_id = bl.project_id \
       AND b2.build_name = bl.build_name AND b2.name = bl.name AND b2.platform = bl.platform \
       AND b2.environment = bl.environment AND b2.branch = bl.branch AND b2.id > bl.id)";

/// The environment of a current baseline, in any environment, branch or commit of the suite, with exactly this image
/// for this snapshot: its own environment's first, then CI's. Covers squash merges (the base branch's next build sees
/// the image the pull request's reviewer approved) and other environments (a Linux agent whose screenshot matches
/// the approved Mac one passes).
async fn approved_before(
    db: &DatabaseConnection,
    project_id: i64,
    snapshot: &Model,
    image: &str,
) -> Result<Option<String>> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!(
                "SELECT s.environment FROM baselines bl \
                 JOIN snapshots s ON s.id = bl.snapshot_id JOIN snapshot_pages p ON p.snapshot_id = s.id \
                 WHERE bl.project_id = $1 AND bl.name = $2 AND bl.platform = $3 AND p.head_image = $4 AND {CURRENT_ROW} \
                 ORDER BY (s.environment = $6) DESC, (s.environment = 'ci') DESC, bl.id DESC LIMIT 1"
            ),
            [
                project_id.into(),
                snapshot.name.clone().into(),
                snapshot.platform.clone().into(),
                image.into(),
                snapshot.build_id.into(),
                snapshot.environment.clone().into(),
            ],
        ))
        .await?;
    Ok(match row {
        Some(r) => Some(r.try_get::<String>("", "environment")?),
        None => None,
    })
}

async fn set_state(db: &DatabaseConnection, snapshot: Model, state: &str, base_id: Option<i64>) -> Result<Model> {
    let mut active = snapshot.into_active_model();
    active.state = Set(state.to_string());
    active.base_snapshot_id = Set(base_id);
    active.error = Set(None);
    Ok(active.update(db).await?)
}

fn page_row(
    position: usize,
    op: &str,
    state: &str,
    head: Option<(usize, &RenderPage)>,
    base: Option<(usize, &RenderPage)>,
    diff_id: Option<i64>,
) -> Page {
    let image = |p: &RenderPage| (!p.image.is_empty()).then(|| p.image.clone());
    let index = |i: usize| i32::try_from(i).unwrap_or(i32::MAX);
    Page {
        position: index(position),
        op: op.to_string(),
        state: state.to_string(),
        head_index: head.map(|(i, _)| index(i)),
        base_index: base.map(|(i, _)| index(i)),
        head_image: head.and_then(|(_, p)| image(p)),
        base_image: base.and_then(|(_, p)| image(p)),
        head_text: head.map(|(_, p)| p.text.clone()),
        base_text: base.map(|(_, p)| p.text.clone()),
        diff_id,
    }
}

async fn store_pages(db: &DatabaseConnection, snapshot_id: i64, rows: Vec<Page>) -> Result<()> {
    pages::insert(db, rows.into_iter().map(|page| NewPage { snapshot_id, page }).collect()).await?;
    Ok(())
}

impl ActiveModel {
    /// # Errors
    /// On a database error.
    pub async fn mark_failed(mut self, db: &DatabaseConnection, error: &str) -> ModelResult<Model> {
        self.state = Set("failed".to_string());
        self.error = Set(Some(error.to_string()));
        Ok(self.update(db).await?)
    }
}

/// One page of a snapshot's comparison, for reviewers (the web app and the MCP server).
#[derive(Clone, Debug, serde::Serialize)]
pub struct PageDetail {
    pub position: i32,
    pub op: String,
    pub state: String,
    pub head_index: Option<i32>,
    pub base_index: Option<i32>,
    pub head_image: Option<String>,
    pub base_image: Option<String>,
    pub overlay_image: Option<String>,
    pub head_url: Option<String>,
    pub base_url: Option<String>,
    pub overlay_url: Option<String>,
    /// Retention deleted this page's images (`models::retention`): the URLs are empty and the diff numbers remain.
    pub expired: bool,
    /// Each side's image size, `[width, height]`, when known: they differ when the page or screenshot was resized
    /// (`diff.size_changed`), and the diff then covers the larger canvas, both images aligned top-left.
    pub base_size: Option<[i32; 2]>,
    pub head_size: Option<[i32; 2]>,
    pub diff: Option<visualci_core::diff::DiffResult>,
    pub text_diff: Vec<visualci_core::text::LineChange>,
}

/// What a reviewer sees of a text snapshot beyond its line diff.
#[derive(Clone, Debug, serde::Serialize)]
pub struct TextDetail {
    /// `text`, `json` or `html`: how it was normalized and compared.
    pub format: String,
    pub base_lines: usize,
    pub head_lines: usize,
    /// JSON: the changes by path (`items[3].price: 10 → 12`), at most `JSON_CHANGE_LIMIT`.
    pub json_changes: Vec<snapshot_text::PathChange>,
    pub json_changes_truncated: bool,
    /// Why it was compared differently from its format (JSON that didn't parse).
    pub note: Option<String>,
    /// The unified diff (`@@` hunks), for agents. Left out of the web app's JSON, which has the lines.
    #[serde(skip)]
    pub unified: String,
    /// Each side's whole normalized text, to show either version as it was: `None` for a side the snapshot doesn't
    /// have (an added snapshot has no base, a removed one no head).
    pub base: Option<String>,
    pub head: Option<String>,
}

pub const JSON_CHANGE_LIMIT: usize = 200;

/// Everything a reviewer sees of a snapshot.
pub struct ReviewDetail {
    pub pages: Vec<PageDetail>,
    pub moved: Vec<visualci_core::text::MovedLine>,
    pub text: Option<TextDetail>,
}

/// Unchanged lines shown around each change, unless the reviewer asks for the whole text.
pub const DEFAULT_CONTEXT: usize = 3;

impl Model {
    /// Every page of the comparison with presigned image URLs, text diffs (with `context` unchanged lines around each
    /// change), the lines that moved to another page, and for text snapshots their format and JSON changes by path.
    ///
    /// # Errors
    /// On a database error.
    pub async fn review_detail(
        &self,
        db: &DatabaseConnection,
        store: &BlobStore,
        context: usize,
    ) -> Result<ReviewDetail> {
        let rows = pages::of(db, store, self).await?;
        self.detail_of(db, store, context, &rows).await
    }

    /// The newest earlier build of this snapshot (same name and platform) on its build's branch, with the snapshot
    /// there: what "Compared with: Previous build" shows. A snapshot that failed or was removed there doesn't count.
    ///
    /// # Errors
    /// On a database error.
    pub async fn previous_on_branch(
        &self,
        db: &DatabaseConnection,
        build: &builds::Model,
    ) -> ModelResult<Option<(builds::Model, Self)>> {
        self.earlier(db, build, None).await
    }

    /// This snapshot in an earlier build of the same project and branch: build `number`, or the newest earlier one.
    ///
    /// # Errors
    /// On a database error.
    pub async fn earlier(
        &self,
        db: &DatabaseConnection,
        build: &builds::Model,
        number: Option<i32>,
    ) -> ModelResult<Option<(builds::Model, Self)>> {
        let row = db
            .query_one_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "SELECT s.id AS snapshot_id, b.id AS build_id FROM snapshots s JOIN builds b ON b.id = s.build_id \
                 WHERE b.project_id = $1 AND b.branch = $2 AND b.number < $3 AND ($4::INT IS NULL OR b.number = $4) \
                   AND s.name = $5 AND s.platform = $6 AND s.state NOT IN ('failed', 'removed', 'pending') \
                 ORDER BY b.number DESC LIMIT 1",
                [
                    build.project_id.into(),
                    build.branch.clone().into(),
                    build.number.into(),
                    number.into(),
                    self.name.clone().into(),
                    self.platform.clone().into(),
                ],
            ))
            .await?;
        let Some(row) = row else { return Ok(None) };
        let (sid, bid): (i64, i64) = (row.try_get("", "snapshot_id")?, row.try_get("", "build_id")?);
        let snapshot = Entity::find_by_id(sid).one(db).await?.ok_or(ModelError::EntityNotFound)?;
        Ok(Some((builds::Model::find_by_id(db, bid).await?, snapshot)))
    }

    /// The comparison of this snapshot's new side with an earlier build's new side (the previous build of the branch,
    /// say): "did the fix answer the comment?". A view only: it changes no state, review or credits. Diffs are computed
    /// on first use and cached like any other (`diffs`).
    ///
    /// # Errors
    /// When an image is missing or can't be diffed.
    pub async fn review_detail_against(
        &self,
        db: &DatabaseConnection,
        store: &BlobStore,
        earlier: &Self,
        options: visualci_core::diff::DiffOptions,
        context: usize,
    ) -> Result<ReviewDetail> {
        let heads = |snapshot: &Self| {
            let snapshot = snapshot.clone();
            async move {
                let mut rows: Vec<Page> =
                    pages::of(db, store, &snapshot).await?.into_iter().filter(|r| r.head_index.is_some()).collect();
                rows.sort_by_key(|r| r.head_index);
                Ok::<_, Error>(rows)
            }
        };
        let (old, new) = (heads(earlier).await?, heads(self).await?);
        let key = |r: &Page| r.head_image.clone().or_else(|| r.head_text.clone()).unwrap_or_default();
        let text = |rows: &[Page]| -> Vec<String> {
            rows.iter().map(|r| r.head_text.clone().unwrap_or_default()).collect()
        };
        let (old_text, new_text) = (text(&old), text(&new));
        let has_text = old_text.iter().chain(&new_text).any(|t| !t.is_empty());
        let ops = align_pages(
            &old.iter().map(key).collect::<Vec<_>>(),
            &new.iter().map(key).collect::<Vec<_>>(),
            has_text.then_some(old_text.as_slice()),
            has_text.then_some(new_text.as_slice()),
        );
        let row = |position: usize, op: &str, state: &str, b: Option<&Page>, h: Option<&Page>, diff_id: Option<i64>| {
            Page {
                position: i32::try_from(position).unwrap_or(i32::MAX),
                op: op.into(),
                state: state.into(),
                head_index: h.and_then(|h| h.head_index),
                base_index: b.and_then(|b| b.head_index),
                head_image: h.and_then(|h| h.head_image.clone()),
                base_image: b.and_then(|b| b.head_image.clone()),
                head_text: h.and_then(|h| h.head_text.clone()),
                base_text: b.and_then(|b| b.head_text.clone()),
                diff_id,
            }
        };
        let mut rows = Vec::new();
        for (position, op) in ops.iter().enumerate() {
            rows.push(match *op {
                PageOp::Unchanged { base: b, head: h } => {
                    row(position, "unchanged", "unchanged", Some(&old[b]), Some(&new[h]), None)
                }
                PageOp::Inserted { head: h } => row(position, "inserted", "changed", None, Some(&new[h]), None),
                PageOp::Removed { base: b } => row(position, "removed", "changed", Some(&old[b]), None, None),
                PageOp::Changed { base: b, head: h } => {
                    let (bp, hp) = (&old[b], &new[h]);
                    match (&bp.head_image, &hp.head_image) {
                        (Some(bi), Some(hi)) => {
                            let diff = diffs::Model::find_or_compute(db, store, bi, hi, options).await?;
                            let state = if diff.is_change() { "changed" } else { "within_threshold" };
                            row(position, "changed", state, Some(bp), Some(hp), Some(diff.id))
                        }
                        _ => {
                            let state = if bp.head_text == hp.head_text { "unchanged" } else { "changed" };
                            row(position, "changed", state, Some(bp), Some(hp), None)
                        }
                    }
                }
            });
        }
        self.detail_of(db, store, context, &rows).await
    }

    async fn detail_of(
        &self,
        db: &DatabaseConnection,
        store: &BlobStore,
        context: usize,
        rows: &[Page],
    ) -> Result<ReviewDetail> {
        let mut pages = Vec::new();
        let (mut base_texts, mut head_texts) = (Vec::new(), Vec::new());
        // Images retention deleted have no blob row any more.
        let named: Vec<String> =
            rows.iter().flat_map(|r| [r.head_image.clone(), r.base_image.clone()]).flatten().collect();
        // The images that still exist (retention deletes some), with their sizes where known.
        let stored: std::collections::HashMap<String, Option<[i32; 2]>> = if named.is_empty() {
            std::collections::HashMap::new()
        } else {
            super::_entities::blobs::Entity::find()
                .filter(super::_entities::blobs::Column::Sha256.is_in(named))
                .all(db)
                .await?
                .into_iter()
                .map(|b| (b.sha256, b.width.zip(b.height).map(|(w, h)| [w, h])))
                .collect()
        };
        let size = |sha: &Option<String>| sha.as_ref().and_then(|s| stored.get(s).copied().flatten());
        for row in rows {
            if let (Some(i), Some(t)) = (row.base_index, &row.base_text) {
                base_texts.push((i, t.clone()));
            }
            if let (Some(i), Some(t)) = (row.head_index, &row.head_text) {
                head_texts.push((i, t.clone()));
            }
            let diff = match row.diff_id {
                Some(id) => diffs::Model::find_by_id(db, id).await.ok(),
                None => None,
            };
            let text_diff = if row.state == "unchanged" {
                Vec::new()
            } else {
                visualci_core::text::page_diff(
                    row.base_text.as_deref().unwrap_or(""),
                    row.head_text.as_deref().unwrap_or(""),
                    context,
                )
            };
            let expired = [&row.head_image, &row.base_image].into_iter().flatten().any(|s| !stored.contains_key(s));
            let overlay = diff.as_ref().and_then(|d| d.overlay_blob.clone()).filter(|_| !expired);
            let url = |s: &Option<String>| s.as_ref().filter(|_| !expired).map(|s| store.download_url(s));
            pages.push(PageDetail {
                position: row.position,
                op: row.op.clone(),
                state: row.state.clone(),
                head_index: row.head_index,
                base_index: row.base_index,
                head_url: url(&row.head_image),
                base_url: url(&row.base_image),
                overlay_url: overlay.as_ref().map(|s| store.download_url(s)),
                expired,
                base_size: size(&row.base_image),
                head_size: size(&row.head_image),
                head_image: row.head_image.clone(),
                base_image: row.base_image.clone(),
                overlay_image: overlay,
                diff: diff.as_ref().and_then(diffs::Model::result),
                text_diff,
            });
        }
        let ordered = |mut v: Vec<(i32, String)>| {
            v.sort_by_key(|(i, _)| *i);
            v.into_iter().map(|(_, t)| t).collect::<Vec<_>>()
        };
        let text = self.text_format().map(|format| {
            let row = rows.first();
            let base = row.and_then(|r| r.base_text.as_deref()).unwrap_or("");
            let head = row.and_then(|r| r.head_text.as_deref()).unwrap_or("");
            let mut detail = text_detail(format, base, head, row.is_some_and(|r| r.base_text.is_some()));
            detail.base = row.and_then(|r| r.base_text.clone());
            detail.head = row.and_then(|r| r.head_text.clone()).filter(|_| self.state != "removed");
            detail
        });
        let moved = if text.is_some() {
            Vec::new()
        } else {
            visualci_core::text::moved_lines(&ordered(base_texts), &ordered(head_texts))
        };
        Ok(ReviewDetail { pages, moved, text })
    }
}

/// The format a text was compared in, its JSON changes by path, and its unified diff. The stored texts are already
/// normalized, so JSON that doesn't parse here was compared as plain text.
fn text_detail(format: Format, base: &str, head: &str, has_base: bool) -> TextDetail {
    let parse = |t: &str| serde_json::from_str::<serde_json::Value>(t);
    let (format, json_changes, truncated, note) = match format {
        Format::Json => match (parse(head), has_base.then(|| parse(base))) {
            (Ok(h), Some(Ok(b))) => {
                let (changes, more) = snapshot_text::json_changes(&b, &h, JSON_CHANGE_LIMIT);
                (Format::Json, changes, more, None)
            }
            (Ok(_), None) => (Format::Json, Vec::new(), false, None),
            (Ok(_), Some(Err(_))) => (
                Format::Json,
                Vec::new(),
                false,
                Some("the base wasn't valid JSON, so there are no changes by path".into()),
            ),
            (Err(e), _) => {
                (Format::Text, Vec::new(), false, Some(format!("not valid JSON ({e}), compared as plain text")))
            }
        },
        other => (other, Vec::new(), false, None),
    };
    TextDetail {
        format: format.as_str().to_string(),
        base_lines: base.lines().count(),
        head_lines: head.lines().count(),
        json_changes,
        json_changes_truncated: truncated,
        note,
        unified: snapshot_text::unified(base, head, DEFAULT_CONTEXT),
        base: None,
        head: None,
    }
}

impl Model {
    /// Accept a changed page as a variant (an alternative baseline image for that page: both versions are fine), or
    /// ignore its change (this exact diff, by fingerprint, in every later build). The snapshot stops being changed when
    /// none of its pages are. Returns the build, recounted.
    ///
    /// # Errors
    /// `ModelError::Message` when the page isn't a changed page or the action is unknown.
    pub async fn page_action(
        self,
        db: &DatabaseConnection,
        build: builds::Model,
        project: &projects::Model,
        position: i32,
        action: &str,
        user_id: Option<i64>,
    ) -> Result<builds::Model> {
        // A snapshot read from another build is unchanged here, and its rows are that build's.
        if self.sourced {
            return Err(Error::BadRequest("only a changed page can be accepted as a variant or ignored".into()));
        }
        let page = snapshot_pages::Entity::find()
            .filter(snapshot_pages::Column::SnapshotId.eq(self.id))
            .filter(snapshot_pages::Column::Position.eq(position))
            .one(db)
            .await?
            .ok_or(Error::NotFound)?;
        if page.state != "changed" || page.op != "changed" {
            return Err(Error::BadRequest("only a changed page can be accepted as a variant or ignored".into()));
        }
        let new_state = match action {
            "variant" => {
                let image = page.head_image.clone().ok_or_else(|| Error::BadRequest("the page has no image".into()))?;
                variants::ActiveModel {
                    project_id: Set(project.id),
                    name: Set(self.name.clone()),
                    platform: Set(self.platform.clone()),
                    page_index: Set(page.head_index.unwrap_or(0)),
                    image: Set(image),
                    created_by: Set(user_id),
                    ..Default::default()
                }
                .insert(db)
                .await?;
                "variant"
            }
            "ignore" => {
                let diff = match page.diff_id {
                    Some(id) => diffs::Model::find_by_id(db, id).await?,
                    None => return Err(Error::BadRequest("the page has no diff to ignore".into())),
                };
                let fingerprint =
                    diff.fingerprint.ok_or_else(|| Error::BadRequest("the diff has no fingerprint".into()))?;
                ignored_changes::ActiveModel {
                    project_id: Set(project.id),
                    name: Set(self.name.clone()),
                    platform: Set(self.platform.clone()),
                    fingerprint: Set(fingerprint),
                    created_by: Set(user_id),
                    ..Default::default()
                }
                .insert(db)
                .await?;
                "ignored"
            }
            _ => return Err(Error::BadRequest("action must be variant or ignore".into())),
        };
        let mut active = page.into_active_model();
        active.state = Set(new_state.to_string());
        active.update(db).await?;

        let remaining = snapshot_pages::Entity::find()
            .filter(snapshot_pages::Column::SnapshotId.eq(self.id))
            .filter(snapshot_pages::Column::State.eq("changed"))
            .count(db)
            .await?;
        if remaining == 0 && self.state == "changed" {
            let ignored = snapshot_pages::Entity::find()
                .filter(snapshot_pages::Column::SnapshotId.eq(self.id))
                .filter(snapshot_pages::Column::State.eq("ignored"))
                .count(db)
                .await?;
            let mut a = self.into_active_model();
            a.state = Set(if ignored > 0 { "ignored" } else { "unchanged" }.to_string());
            a.update(db).await?;
        }
        build.recount(db).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_detail_lists_changes_by_path() {
        let d = text_detail(Format::Json, "{\"price\": 10, \"x\": 1}", "{\"price\": 12, \"x\": 1}", true);
        assert_eq!(d.format, "json");
        assert_eq!(
            d.json_changes.iter().map(snapshot_text::PathChange::line).collect::<Vec<_>>(),
            vec!["price: 10 → 12"]
        );
        assert!(d.unified.contains("@@"));
        assert!(d.note.is_none());
    }

    #[test]
    fn invalid_json_is_shown_as_text_with_a_note() {
        let d = text_detail(Format::Json, "", "{oops", false);
        assert_eq!(d.format, "text");
        assert!(d.note.unwrap().contains("not valid JSON"));
        let added = text_detail(Format::Json, "", "{}", false);
        assert!(added.json_changes.is_empty() && added.note.is_none());
    }
}

/// How big a snapshot's change is, for putting the biggest in front of a reviewer first: the largest share of a page
/// that changed (an inserted or removed page counts whole; for text, the share of lines added or removed) and, to
/// break ties, how many pixels (or lines) changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct ChangeSize {
    pub fraction: f64,
    pub amount: i64,
}

/// The order snapshots are listed in for review.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReviewOrder {
    /// Changed snapshots, the largest change first; then added, removed, failed and the rest. The default.
    #[default]
    Change,
    /// By name.
    Name,
}

/// Each changed snapshot's [`ChangeSize`] in a build, by snapshot id.
///
/// # Errors
/// On a database error.
pub async fn change_sizes(
    db: &impl ConnectionTrait,
    build_id: i64,
) -> ModelResult<std::collections::HashMap<i64, ChangeSize>> {
    let mut sizes = std::collections::HashMap::new();
    let pixels = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT p.snapshot_id, \
               MAX(CASE WHEN p.op IN ('inserted', 'removed') THEN 1.0 ELSE COALESCE(d.changed_fraction, 0) END) \
                 AS fraction, \
               COALESCE(SUM(d.changed_pixels), 0)::BIGINT AS amount \
             FROM snapshot_pages p JOIN snapshots s ON s.id = p.snapshot_id LEFT JOIN diffs d ON d.id = p.diff_id \
             WHERE s.build_id = $1 AND s.kind <> 'text' AND p.state = 'changed' GROUP BY p.snapshot_id",
            [build_id.into()],
        ))
        .await?;
    for r in pixels {
        sizes.insert(
            r.try_get::<i64>("", "snapshot_id")?,
            ChangeSize { fraction: r.try_get::<f64>("", "fraction")?, amount: r.try_get::<i64>("", "amount")? },
        );
    }
    let texts = db
        .query_all_raw(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT p.snapshot_id, bt.body AS base_text, ht.body AS head_text FROM snapshot_pages p \
             JOIN snapshots s ON s.id = p.snapshot_id \
             LEFT JOIN texts bt ON bt.sha256 = p.base_text_sha LEFT JOIN texts ht ON ht.sha256 = p.head_text_sha \
             WHERE s.build_id = $1 AND s.kind = 'text' AND p.state = 'changed'",
            [build_id.into()],
        ))
        .await?;
    for r in texts {
        let (base, head) = (
            r.try_get::<Option<String>>("", "base_text")?.unwrap_or_default(),
            r.try_get::<Option<String>>("", "head_text")?.unwrap_or_default(),
        );
        let changed = visualci_core::text::page_diff(&base, &head, 0).iter().filter(|l| l.tag != " ").count();
        let lines = base.lines().count().max(head.lines().count()).max(1);
        let size = ChangeSize {
            #[allow(clippy::cast_precision_loss)]
            fraction: (changed as f64 / lines as f64).min(1.0),
            amount: i64::try_from(changed).unwrap_or(i64::MAX),
        };
        let entry = sizes.entry(r.try_get::<i64>("", "snapshot_id")?).or_default();
        if size.fraction > entry.fraction {
            *entry = size;
        }
    }
    Ok(sizes)
}

/// The review order of a state: what needs a decision first.
fn state_rank(state: &str) -> u8 {
    match state {
        "changed" => 0,
        "added" => 1,
        "removed" => 2,
        "failed" => 3,
        "pending" => 4,
        "ignored" => 5,
        _ => 6,
    }
}

/// Sort a build's snapshots for review. Ties go by name and platform, so the order is the same every time.
pub fn sort_for_review(list: &mut [Model], sizes: &std::collections::HashMap<i64, ChangeSize>, order: ReviewOrder) {
    let by_name = |a: &Model, b: &Model| a.name.cmp(&b.name).then_with(|| a.platform.cmp(&b.platform));
    match order {
        ReviewOrder::Name => list.sort_by(by_name),
        ReviewOrder::Change => list.sort_by(|a, b| {
            let (sa, sb) =
                (sizes.get(&a.id).copied().unwrap_or_default(), sizes.get(&b.id).copied().unwrap_or_default());
            state_rank(&a.state)
                .cmp(&state_rank(&b.state))
                .then_with(|| sb.fraction.total_cmp(&sa.fraction))
                .then_with(|| sb.amount.cmp(&sa.amount))
                .then_with(|| by_name(a, b))
        }),
    }
}
