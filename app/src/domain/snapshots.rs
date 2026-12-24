//! Snapshots: one named item in a build (a document, an image or a text), and how it compares with its baseline.

use laravel::db;
use serde::Deserialize;
use visualci_core::snapshot_text::{Format, IgnoreRules};

use crate::models::Snapshot;

mod registering;
pub use registering::{Registered, Registration, register, register_all, usable_renders};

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
    /// With its backslashes as `/` ([`super::snapshot_names`]).
    #[serde(deserialize_with = "super::snapshot_names::deserialize")]
    pub name: String,
    #[serde(default)]
    pub platform: String,
    /// `document`, `image` or `text`. A failure ([`Self::error`]) may leave it out: it's then a document.
    #[serde(default)]
    pub kind: String,
    /// Documents: the PDF fingerprint. Images: the pixel fingerprint. Text: the SHA-256 of the text. Optional
    /// (sc-8999): without it, the server uses the one it computed for the file, or computes it once the file arrives.
    #[serde(default)]
    pub fingerprint: Option<String>,
    /// SHA-256 of the file's bytes. Not with [`Self::error`].
    #[serde(default)]
    pub sha256: String,
    #[serde(default, deserialize_with = "super::lenient::number")]
    pub size: i64,
    #[serde(default)]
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
    /// The test crashed before it wrote the file (sc-9177): the snapshot is failed with this message, in place under
    /// its own name, so the build shows it as failed rather than removed. Sent with no file (`sha256`, `size` and
    /// `content_type` left out). Approving it keeps the previous baseline.
    #[serde(default)]
    pub error: Option<String>,
    /// The CLI ran the tests more than once (`visualci test --runs N`) and this snapshot came out differently between
    /// runs (sc-10697): it's marked unstable (`runs`). The build's conclusion doesn't change. A client's captures that
    /// never settled (`meta.unsettled_after_captures`) mark it `capture`.
    #[serde(default)]
    pub unstable: bool,
}

/// The longest failure message a client may send ([`SnapshotParams::error`]).
pub const MAX_ERROR_BYTES: usize = 16 * 1024;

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
        if self.meta.to_string().len() > 16 * 1024 {
            return Err(format!("{}: meta must be under 16 KB", self.name));
        }
        if self.platform.len() > 200 {
            return Err(format!("{}: platform is too long", self.name));
        }
        if self.platform == CONFIG_PLATFORM {
            return Err(format!("{}: the platform {CONFIG_PLATFORM:?} is reserved", self.name));
        }
        if !KINDS.contains(&self.kind()) {
            return Err(format!("{}: kind must be one of {KINDS:?}", self.name));
        }
        if let Some(error) = &self.error {
            if error.trim().is_empty() || error.len() > MAX_ERROR_BYTES {
                return Err(format!("{}: error must be 1 to {MAX_ERROR_BYTES} bytes", self.name));
            }
            if !self.sha256.is_empty() || self.size != 0 || !self.content_type.is_empty() {
                return Err(format!(
                    "{}: a failure (error) has no file: leave out sha256, size and content_type",
                    self.name
                ));
            }
            return Ok(());
        }
        if self.content_type.is_empty() || self.content_type.len() > 255 {
            return Err(format!("{}: content_type must be 1 to 255 characters", self.name));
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
        if !hex64(&self.sha256) || self.fingerprint.as_deref().is_some_and(|f| !hex64(f)) {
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

    /// The snapshot's kind: a failure sent without one is a document.
    #[must_use]
    pub fn kind(&self) -> &str {
        if self.kind.is_empty() && self.error.is_some() { "document" } else { &self.kind }
    }

    /// A text snapshot's format: the explicit one, else from the content type, else from the name's extension.
    pub fn text_format(&self) -> Option<Format> {
        (self.kind() == "text")
            .then(|| Format::detect(self.format.as_deref(), Some(&self.content_type), Some(&self.name)))
    }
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

/// Whether the build's unreviewed changes still wait for a review: it finished comparing and is pending (or rejected,
/// whose other changes wait too). A baseline or an approved build waits for nobody, whatever its snapshots' reviews.
#[must_use]
pub fn awaits_review(build: &crate::models::Build) -> bool {
    build.state == "completed" && matches!(build.review_state.as_str(), "pending" | "rejected")
}

/// How many of the build's changes wait for a review in it: changed, added or removed, and neither approved nor
/// rejected in this build, while the build waits for one ([`awaits_review`]). The same snapshots `get_build`
/// lists with `review: "pending"`, the visualci.yml item included.
///
/// # Errors
/// On a database error.
pub async fn unreviewed(build: &crate::models::Build) -> laravel::Result<i64> {
    if !awaits_review(build) {
        return Ok(0);
    }
    let build_id = build.id;
    let n = db::query!(
        "SELECT COUNT(*)::BIGINT FROM effective_snapshots WHERE build_id = {build_id} \
         AND state IN ('changed', 'added', 'removed') AND review IS NULL"
    )
    .scalar::<i64>()
    .await?;
    Ok(n.unwrap_or(0))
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
