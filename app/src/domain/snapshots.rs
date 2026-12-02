//! Snapshots: one named item in a build (a document, an image or a text), and how it compares with its baseline.

use laravel::db;
use serde::Deserialize;
use visualci_core::snapshot_text::{Format, IgnoreRules};

use crate::models::{Build, Render, Snapshot};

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
    #[serde(deserialize_with = "super::lenient::number")]
    pub size: i64,
    pub content_type: String,
    #[serde(default, deserialize_with = "super::lenient::optional")]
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
        let hex64 = crate::storage::blobs::valid_sha256;
        if self.name.trim().is_empty() || self.name.len() > 500 {
            return Err(format!("snapshot name must be 1 to 500 characters: {:?}", self.name));
        }
        if self.content_type.is_empty() || self.content_type.len() > 255 {
            return Err(format!("{}: content_type must be 1 to 255 characters", self.name));
        }
        if self.meta.to_string().len() > 16 * 1024 {
            return Err(format!("{}: meta must be under 16 KB", self.name));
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
        if self.size <= 0 || u64::try_from(self.size).is_ok_and(|s| s > crate::storage::blobs::MAX_BLOB_BYTES) {
            return Err(format!(
                "{}: size must be between 1 and {} bytes",
                self.name,
                crate::storage::blobs::MAX_BLOB_BYTES
            ));
        }
        if !hex64(&self.sha256) || !hex64(&self.fingerprint) {
            return Err(format!("{}: sha256 and fingerprint must be lowercase hex SHA-256 digests", self.name));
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
    pub snapshot: Snapshot,
    /// Upload the file: its blob isn't stored yet and no render of it exists.
    pub needs_upload: bool,
}

/// A usable render of this source with these settings, if one exists: done, queued or rendering.
///
/// # Errors
/// On a database error.
pub async fn usable_render(project_id: i64, fingerprint: &str, renderer: &str) -> laravel::Result<Option<Render>> {
    let found = Render::query()
        .filter(
            Render::project_id.eq(project_id)
                & Render::source_fingerprint.eq(fingerprint)
                & Render::renderer.eq(renderer)
                & Render::state.ne("failed"),
        )
        .first()
        .await?;
    // Reused: retention leaves its images and texts alone while this build is new.
    if let Some(r) = &found {
        super::renders::mark_used(r.id).await?;
    }
    Ok(found)
}

/// Record a snapshot in a build (replacing one with the same name and platform), and say whether its file must be
/// uploaded. The same name twice with the same file is a retry and fine; other content is a naming bug in the suite
/// (two jobs or shards sending one name), refused with [`ALREADY_UPLOADED`] in the message.
///
/// # Errors
/// `Ok(Err(message))` for a conflict; `Err` on a database error.
pub async fn register(
    build: &Build,
    settings: &super::build_settings::BuildSettings<'_>,
    renderer_version: &str,
    params: &SnapshotParams,
) -> laravel::Result<Result<Registration, String>> {
    let renderer_key = settings.renderer_key(params.engine.as_deref(), renderer_version);
    let render = if params.kind == "document" {
        usable_render(build.project_id, &params.fingerprint, &renderer_key).await?
    } else {
        None
    };
    let blob = super::blobs::register(&params.sha256, params.size, &params.content_type).await?;
    let needs_upload = render.is_none() && !super::blobs::is_uploaded(&blob);

    let pid = laravel::str::uuid7();
    let build_id = build.id;
    let group_key = super::groups::grouping(build.group_depth).key(&params.name);
    let format = params.text_format().map(|f| f.as_str().to_string());
    let render_id = render.as_ref().map(|r| r.id);
    let meta = if params.meta.is_null() { serde_json::json!({}) } else { params.meta.clone() };
    let ignore_rules = serde_json::to_value(params.ignore.clone().unwrap_or_default()).unwrap_or_default();
    let environment = super::environments::for_kind(&params.kind, &build.environment);
    let (name, platform, kind, fingerprint, sha256, engine, threshold, aa) = (
        &params.name,
        &params.platform,
        &params.kind,
        &params.fingerprint,
        &params.sha256,
        &params.engine,
        params.threshold,
        params.ignore_anti_aliasing,
    );
    // One statement, so two shards racing with different files can't both win: the update applies only over a row
    // carried forward or holding the same file (a retried job), and no row back means another file already has the name.
    let saved: Option<i64> = db::query!(
        "INSERT INTO snapshots (pid, build_id, group_key, name, platform, kind, format, source_fingerprint, source_blob, \
           render_id, engine, threshold, ignore_anti_aliasing, meta, ignore_rules, environment, state, \
           matched_environment, baseline_id) \
         VALUES ({pid}, {build_id}, {group_key}, {name}, {platform}, {kind}, {format}, {fingerprint}, {sha256}, \
           {render_id}, {engine}, {threshold}, {aa}, {meta}, {ignore_rules}, {environment}, 'pending', NULL, NULL) \
         ON CONFLICT (build_id, name, platform) DO UPDATE SET kind = EXCLUDED.kind, format = EXCLUDED.format, \
           source_fingerprint = EXCLUDED.source_fingerprint, source_blob = EXCLUDED.source_blob, \
           render_id = EXCLUDED.render_id, engine = EXCLUDED.engine, threshold = EXCLUDED.threshold, \
           ignore_anti_aliasing = EXCLUDED.ignore_anti_aliasing, meta = EXCLUDED.meta, \
           ignore_rules = EXCLUDED.ignore_rules, environment = EXCLUDED.environment, state = EXCLUDED.state, \
           matched_environment = NULL, baseline_id = NULL, group_key = EXCLUDED.group_key, carried_forward = false, \
           base_snapshot_id = NULL, review = NULL, error = NULL, updated_at = now() \
         WHERE snapshots.carried_forward OR snapshots.source_blob = EXCLUDED.source_blob \
         RETURNING id"
    )
    .scalar()
    .await?;
    let Some(id) = saved else {
        let platform = if params.platform.is_empty() { String::new() } else { format!(" ({})", params.platform) };
        return Ok(Err(format!(
            "{}{platform} was {ALREADY_UPLOADED} with other content: snapshot names must be unique across a build's \
             jobs and shards",
            params.name
        )));
    };
    let snapshot = Snapshot::find_or_fail(id).await?;
    Ok(Ok(Registration { snapshot, needs_upload }))
}

/// Every snapshot of a build, its own and those it reads from earlier builds (`effective_snapshots`), by name and
/// platform. A row read from another build is `sourced`: unchanged, compared with itself, never reviewed, and its
/// id and pid are the holder's.
///
/// # Errors
/// On a database error.
pub async fn of_build(build_id: i64) -> laravel::Result<Vec<Snapshot>> {
    db::query!("SELECT * FROM effective_snapshots WHERE build_id = {build_id} ORDER BY name, platform")
        .select_as()
        .await
}

/// A build's snapshot by pid: one of its own, or one it reads from another build.
///
/// # Errors
/// On a database error.
pub async fn in_build(build_id: i64, pid: laravel::str::Uuid) -> laravel::Result<Option<Snapshot>> {
    db::query!("SELECT * FROM effective_snapshots WHERE build_id = {build_id} AND pid = {pid}").select_one_as().await
}

/// A text snapshot's format (`None` for documents and images). Plain text when none was stored.
#[must_use]
pub fn text_format(snapshot: &Snapshot) -> Option<Format> {
    (snapshot.kind == "text").then(|| snapshot.format.as_deref().and_then(Format::parse).unwrap_or(Format::Text))
}

/// Whether this is the build's "visualci.yml" item.
#[must_use]
pub fn is_config_item(snapshot: &Snapshot) -> bool {
    snapshot.platform == CONFIG_PLATFORM
}

/// Whether a snapshot's state needs a person to look at it.
#[must_use]
pub fn is_change(snapshot: &Snapshot) -> bool {
    matches!(snapshot.state.as_str(), "changed" | "added" | "removed")
}

/// Ignore rules set in the test for this snapshot.
#[must_use]
pub fn own_ignore_rules(snapshot: &Snapshot) -> IgnoreRules {
    serde_json::from_value(snapshot.ignore_rules.clone()).unwrap_or_default()
}

/// The build's snapshots that `review`'s `only` picks: its `added` or `changed` ones, or the `matching` changes (made
/// only of changes a merged pull request approved). The visualci.yml item is never picked.
///
/// # Errors
/// `Ok(Err(message))` for another `only`, or when nothing is picked; `Err` on a database error.
pub async fn picked_by(build_id: i64, only: &str) -> laravel::Result<Result<Vec<i64>, String>> {
    if !matches!(only, "added" | "changed" | "matching") {
        return Ok(Err(format!("only must be added, changed or matching, not {only:?}")));
    }
    let ids: Vec<i64> = of_build(build_id)
        .await?
        .into_iter()
        .filter(|s| !is_config_item(s) && !s.sourced)
        .filter(
            |s| if only == "matching" { s.state == "changed" && s.matches_build_id.is_some() } else { s.state == only },
        )
        .map(|s| s.id)
        .collect();
    if ids.is_empty() {
        return Ok(Err(if only == "matching" {
            "this build has no changes that match another pull request's approved change".to_string()
        } else {
            format!("this build has no {only} snapshots")
        }));
    }
    Ok(Ok(ids))
}

/// A build's snapshots with this name (one per platform), its own and those it reads from earlier builds.
///
/// # Errors
/// On a database error.
pub async fn named_in_build(build_id: i64, name: &str) -> laravel::Result<Vec<Snapshot>> {
    db::query!("SELECT * FROM effective_snapshots WHERE build_id = {build_id} AND name = {name} ORDER BY platform")
        .select_as()
        .await
}
