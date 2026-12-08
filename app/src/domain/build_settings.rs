//! The settings one build runs with: its `visualci.yml` where the file sets a field, the project's settings
//! otherwise, and a snapshot's own overrides (from the test or the upload) on top.
//!
//! The file may change settings, but not quietly loosen review: its `ci_mode` can only tighten the project's, and a
//! file that hides more than its base build's did (new or wider ignore rules, a higher threshold or `max_changed`) makes the build
//! show a "visualci.yml" change that has to be approved (see `hides_more_than`).

use globset::GlobMatcher;
use laravel::db;
use serde::Serialize;
use visualci_core::config::{self, Config, ImageMask, ScopedIgnoreRule, Threshold};
use visualci_core::snapshot_text::{CompiledRules, IgnoreRules};
use visualci_core::tolerance::{MaxChanged, Tolerance};

use crate::models::{Build, Project, Snapshot};

pub struct BuildSettings<'a> {
    pub project: &'a Project,
    /// The build's `visualci.yml`, when it was sent one.
    pub config: Option<Config>,
    /// Where the ignore rules come from, and each with its glob compiled once.
    source: Source,
    rules: Vec<(Option<GlobMatcher>, ScopedIgnoreRule)>,
    /// The file's thresholds by glob (one number is the glob `**`).
    thresholds: Vec<(GlobMatcher, String, f64)>,
}

/// Where a setting or rule came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The build's `visualci.yml`.
    File,
    /// Set next to the assertion, in the test (the upload's `ignore`).
    Test,
    /// The project's settings.
    Project,
}

/// An ignore rule that applies to a snapshot, and where it came from.
#[derive(Clone, Debug, Serialize)]
pub struct AppliedRule {
    pub source: Source,
    /// The rule's glob; `None` for rules set in the test, which apply to that snapshot only.
    pub snapshots: Option<String>,
    pub json_paths: Vec<String>,
    pub text_patterns: Vec<String>,
}

const MODES: &[&str] = &["review", "wait", "strict"];

fn strictness(mode: &str) -> usize {
    MODES.iter().position(|m| *m == mode).unwrap_or(0)
}

/// `error_code` of a build that failed because its stored `visualci.yml` no longer validates.
pub const CONFIG_INVALID: &str = "config_invalid";

/// A build's stored `visualci.yml` that no longer validates: one an earlier version accepted that a later, stricter
/// one refuses, or one a parsing bug refuses. The build's settings can't be known, so nothing falls back to the
/// project's quietly: processing fails the build with this message, early comparisons and uploads refuse with it, and
/// pages that show an already-compared build add it to the build's warnings ([`warnings_of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigInvalid {
    /// The parser's message, naming the field: `threshold: a threshold is a number, not "x"`.
    pub reason: String,
}

impl std::fmt::Display for ConfigInvalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "visualci.yml no longer validates: {}; send the build again", self.reason)
    }
}

impl std::error::Error for ConfigInvalid {}

/// Parse a `visualci.yml` sent as JSON, with a message that names the field at fault (`threshold: …`,
/// `pdf.dpi: …`). Creation and every later read of a stored config use this, so they agree.
///
/// # Errors
/// The first problem, prefixed with the path to the field when it's not the top level.
pub fn parse_config(value: &serde_json::Value) -> Result<Config, String> {
    let config: Config = serde_path_to_error::deserialize(value.clone()).map_err(|e| {
        let path = e.path().to_string();
        let inner = e.into_inner();
        if path == "." { inner.to_string() } else { format!("{path}: {inner}") }
    })?;
    config.validate()?;
    Ok(config)
}

/// A build's stored `visualci.yml`, parsed: `Ok(None)` when it was sent none.
///
/// # Errors
/// When the stored file no longer validates.
pub fn stored_config(build: &Build) -> Result<Option<Config>, ConfigInvalid> {
    match &build.config {
        Some(v) if !v.is_null() => parse_config(v).map(Some).map_err(|reason| ConfigInvalid { reason }),
        _ => Ok(None),
    }
}

/// What the build's visualci.yml says about comparing, without where uploads come from, the gallery or the project:
/// whether a skipped build's file changed (`reruns`, sc-10932). `None` for no file (a stored `null` too).
#[must_use]
pub fn comparing_config(build: &Build) -> Option<serde_json::Value> {
    let mut config = build.config.clone().filter(|c| !c.is_null())?;
    config.as_object_mut().map(|o| ["project", "group_depth", "uploads", "gallery"].map(|k| o.remove(k)));
    Some(config)
}

/// The warning for a build whose visualci.yml asks for a gallery the project has turned off (or never turned on).
pub const GALLERY_OFF: &str = "visualci.yml's gallery names screenshots to publish, but this project's gallery is off, \
     so none of them is public. Turn the gallery on in the project's settings (gallery_enabled) to publish them.";

/// The warnings to show with a build: the ones stored when it was created and processed, and, when its stored
/// `visualci.yml` no longer validates and the build didn't already fail for it, that problem first. Used by every view
/// of a build (the API and MCP answers, the build's page, its check), so a build compared before its file stopped
/// validating says so wherever it's read. A file whose `gallery` asks to publish screenshots while the project's gallery
/// is off says that too, since nothing it names is public until someone turns the gallery on.
#[must_use]
pub fn warnings_of(project: &Project, build: &Build) -> Vec<String> {
    let mut out: Vec<String> = serde_json::from_value(build.warnings.clone()).unwrap_or_default();
    let config = stored_config(build);
    if !project.gallery_enabled
        && let Ok(Some(c)) = &config
        && c.gallery.as_ref().is_some_and(|g| !g.groups.is_empty())
    {
        out.push(GALLERY_OFF.to_string());
    }
    if build.error_code.as_deref() != Some(CONFIG_INVALID)
        && let Err(e) = config
    {
        out.insert(
            0,
            format!(
                "visualci.yml no longer validates: {}. This build was compared before the file stopped validating, \
                 and is now shown with the project's settings; send the build again to compare it with a valid file.",
                e.reason
            ),
        );
    }
    out
}

impl<'a> BuildSettings<'a> {
    /// The settings a build runs with. Every path that compares, registers or uploads uses this and refuses (or fails
    /// the build) on the error.
    ///
    /// # Errors
    /// When the build's stored `visualci.yml` no longer validates.
    pub fn new(project: &'a Project, build: &Build) -> Result<Self, ConfigInvalid> {
        Ok(Self::with_config(project, stored_config(build)?))
    }

    /// The settings for showing a build that has already been compared or has failed: its own, or when its stored
    /// `visualci.yml` no longer validates, the project's. That case is never silent: [`warnings_of`] adds the problem to
    /// the build's warnings in every view, and a build processed since fails with it. Never use this to compare.
    #[must_use]
    pub fn shown(project: &'a Project, build: &Build) -> Self {
        Self::with_config(project, stored_config(build).unwrap_or(None))
    }

    /// The project's settings alone, as for a build sent without a `visualci.yml`.
    #[must_use]
    pub fn of_project(project: &'a Project) -> Self {
        Self::with_config(project, None)
    }

    fn with_config(project: &'a Project, config: Option<Config>) -> Self {
        let (source, scoped) = match config.as_ref().and_then(|c| c.ignore.clone()) {
            Some(rules) => (Source::File, rules),
            None => (Source::Project, super::projects::ignore_rules(project)),
        };
        let rules = scoped.into_iter().map(|r| (config::glob(&r.snapshots).ok(), r)).collect();
        let thresholds = match config.as_ref().and_then(|c| c.threshold.clone()) {
            Some(Threshold::All(t)) => vec![("**".to_string(), t)],
            Some(Threshold::ByGlob(map)) => map.into_iter().collect(),
            None => vec![],
        }
        .into_iter()
        .filter_map(|(g, t)| config::glob(&g).ok().map(|m| (m, g, t)))
        .collect();
        Self { project, config, source, rules, thresholds }
    }

    /// The scoped ignore rules in force: the file's when it has `ignore`, else the project's.
    pub fn scoped_rules(&self) -> (Source, Vec<ScopedIgnoreRule>) {
        (self.source, self.rules.iter().map(|(_, r)| r.clone()).collect())
    }

    /// Every text ignore rule that applies to a snapshot, with its source.
    pub fn applied_rules(&self, snapshot: &Snapshot) -> Vec<AppliedRule> {
        let mut out: Vec<AppliedRule> = self
            .rules
            .iter()
            .filter(|(m, r)| {
                m.as_ref().is_some_and(|m| m.is_match(&snapshot.name))
                    && !(r.json_paths.is_empty() && r.text_patterns.is_empty())
            })
            .map(|(_, r)| AppliedRule {
                source: self.source,
                snapshots: Some(r.snapshots.clone()),
                json_paths: r.json_paths.clone(),
                text_patterns: r.text_patterns.clone(),
            })
            .collect();
        let own: IgnoreRules = serde_json::from_value(snapshot.ignore_rules.clone()).unwrap_or_default();
        if !own.is_empty() {
            out.push(AppliedRule {
                source: Source::Test,
                snapshots: None,
                json_paths: own.json_paths,
                text_patterns: own.text_patterns,
            });
        }
        out
    }

    /// The ignore rules for a snapshot, parsed. They're applied to both sides of the comparison, so a newly ignored
    /// value stops showing as a change without approving the baseline again. Each rule is parsed on its own, so a
    /// rule that no longer parses is skipped (and logged) without dropping the others.
    pub fn compiled_rules(&self, snapshot: &Snapshot) -> CompiledRules {
        let mut out = CompiledRules::default();
        for r in self.applied_rules(snapshot) {
            let rules = IgnoreRules { json_paths: r.json_paths, text_patterns: r.text_patterns };
            match rules.compile() {
                Ok(c) => out.extend(c),
                Err(e) => {
                    tracing::warn!(snapshot = snapshot.id, rule = ?r.snapshots, error = %e, "skipping an invalid ignore rule")
                }
            }
        }
        out
    }

    /// The areas of a snapshot's images left out of its diffs: the `region` and `rects` of every rule in force whose
    /// glob matches its name. Like text rules, they're the build's own (its file's, else the project's), read when the
    /// build is compared or looked at.
    pub fn image_mask(&self, snapshot: &Snapshot) -> ImageMask {
        let mut out = ImageMask::default();
        for (_, r) in self.rules.iter().filter(|(m, _)| m.as_ref().is_some_and(|m| m.is_match(&snapshot.name))) {
            out.add(r);
        }
        out
    }

    /// The `pdf_text_patterns` of every rule in force whose glob matches a snapshot name, without repeats
    /// ([`visualci_core::pdf_text`]).
    pub fn pdf_text_patterns(&self, name: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (_, r) in self.rules.iter().filter(|(m, _)| m.as_ref().is_some_and(|m| m.is_match(name))) {
            for p in &r.pdf_text_patterns {
                if !out.contains(p) {
                    out.push(p.clone());
                }
            }
        }
        out
    }

    /// A document's `pdf_text_patterns`, compiled (each rule has at most [`visualci_core::pdf_text::MAX_PATTERNS`]),
    /// and none for a snapshot that isn't a document. A pattern that doesn't compile (rules are checked when they're
    /// saved) is left out.
    pub fn compiled_pdf_text_patterns(&self, snapshot: &Snapshot) -> Vec<(String, regex::Regex)> {
        if snapshot.kind != "document" {
            return Vec::new();
        }
        self.pdf_text_patterns(&snapshot.name)
            .into_iter()
            .filter_map(|p| visualci_core::pdf_text::compile(std::slice::from_ref(&p)).ok()?.pop())
            .collect()
    }

    /// The file's threshold for a snapshot name: the longest matching glob's.
    fn file_threshold(&self, name: &str) -> Option<f64> {
        self.thresholds.iter().filter(|(m, _, _)| m.is_match(name)).max_by_key(|(_, g, _)| g.len()).map(|(_, _, t)| *t)
    }

    /// Diff options for a snapshot: its own threshold, else the file's for its name, else the project's.
    pub fn diff_options(&self, snapshot: &Snapshot) -> visualci_core::diff::DiffOptions {
        let threshold = snapshot.threshold.or_else(|| self.file_threshold(&snapshot.name));
        super::projects::diff_options(self.project, threshold, snapshot.ignore_anti_aliasing)
    }

    /// The file's `max_changed` by glob (one value is the glob `**`).
    fn tolerances(&self) -> Vec<(String, MaxChanged)> {
        match self.config.as_ref().and_then(|c| c.max_changed.clone()) {
            Some(Tolerance::All(t)) => vec![("**".to_string(), t)],
            Some(Tolerance::ByGlob(map)) => map.into_iter().collect(),
            None => vec![],
        }
    }

    /// How much of a snapshot's page may change and still count as within tolerance: the file's for its name (the
    /// longest matching glob), else the project's; `None` when neither sets one.
    pub fn max_changed(&self, snapshot: &Snapshot) -> Option<MaxChanged> {
        let file = self.config.as_ref().and_then(|c| c.max_changed.as_ref());
        file.and_then(|t| t.for_snapshot(&snapshot.name)).or_else(|| super::projects::max_changed(self.project))
    }

    /// The render cache key for a document: the snapshot's engine, else the file's, else the project's, at the file's
    /// DPI or the project's, with `+text` after the DPI when a `pdf_text_patterns` rule applies to the snapshot `name`
    /// (the render then reads each page's text with its position).
    pub fn renderer_key(&self, name: &str, engine: Option<&str>, renderer_version: &str) -> String {
        let pdf = self.config.as_ref().and_then(|c| c.pdf.as_ref());
        let engine = engine
            .map(str::to_string)
            .or_else(|| pdf.and_then(|p| p.engine).map(|e| e.as_str().to_string()))
            .unwrap_or_else(|| self.project.renderer.clone());
        let dpi = pdf.and_then(|p| p.dpi).unwrap_or(self.project.dpi);
        let key = super::projects::renderer_key(&engine, dpi, renderer_version);
        if self.pdf_text_patterns(name).is_empty() { key } else { super::projects::with_text_layout(&key) }
    }

    /// The CI mode: the file's when it's stricter than the project's (review, then wait, then strict), else the
    /// project's. The file can't loosen it.
    pub fn ci_mode(&self) -> &str {
        match self.config.as_ref().and_then(|c| c.ci_mode) {
            Some(m) if strictness(m.as_str()) >= strictness(&self.project.ci_mode) => m.as_str(),
            _ => self.project.ci_mode.as_str(),
        }
    }

    /// Warnings about the file that don't stop the build.
    pub fn config_warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(m) = self.config.as_ref().and_then(|c| c.ci_mode)
            && strictness(m.as_str()) < strictness(&self.project.ci_mode)
        {
            out.push(format!(
                "visualci.yml sets ci_mode: {}, but the project's mode is {}. The file can only make the mode \
                 stricter, so {} applies.",
                m.as_str(),
                self.project.ci_mode,
                self.project.ci_mode
            ));
        }
        out
    }

    /// The scoped ignore rules whose globs matched none of these snapshot names.
    pub fn unmatched_rules<'n>(&self, names: impl IntoIterator<Item = &'n str> + Clone) -> Vec<&ScopedIgnoreRule> {
        self.rules
            .iter()
            .filter(|(m, _)| !names.clone().into_iter().any(|n| m.as_ref().is_some_and(|m| m.is_match(n))))
            .map(|(_, r)| r)
            .collect()
    }

    /// A warning for each visualci.yml ignore rule that matches none of `names` (a build's snapshots), nor anything
    /// else in the project: a visualci.yml the project's suites share has rules for the others' snapshots, so one
    /// warns only when it matches nothing any suite has now ([`project_names`], sc-10997).
    ///
    /// # Errors
    /// On a database error.
    pub async fn unmatched_rule_warnings(
        &self,
        names: &[String],
        build: &crate::models::Build,
    ) -> laravel::Result<Vec<String>> {
        if self.scoped_rules().0 != Source::File || self.unmatched_rules(names.iter().map(String::as_str)).is_empty() {
            return Ok(Vec::new());
        }
        let known = project_names(build.project_id, &build.branch).await?;
        let all = names.iter().chain(&known).map(String::as_str);
        Ok(self
            .unmatched_rules(all)
            .into_iter()
            .map(|rule| {
                format!(
                    "The ignore rule for {:?} in visualci.yml matched no snapshot in this build or any other suite of \
                     the project. Globs match snapshot names as VisualCI shows them, without the root of the uploaded \
                     path.",
                    rule.snapshots
                )
            })
            .collect())
    }

    /// The settings that decide what counts as a change, as JSON: the ignore rules and thresholds in force. Shown as
    /// the "visualci.yml" item when they hide more than the base build's.
    pub fn review_settings(&self) -> serde_json::Value {
        let threshold: serde_json::Value = if self.thresholds.is_empty() {
            serde_json::json!(self.project.threshold)
        } else {
            self.thresholds
                .iter()
                .map(|(_, g, t)| (g.clone(), serde_json::json!(t)))
                .collect::<serde_json::Map<_, _>>()
                .into()
        };
        let mut out = serde_json::json!({
            "ignore": self.rules.iter().map(|(_, r)| r).collect::<Vec<_>>(),
            "ignore_from": self.source,
            "threshold": threshold,
        });
        // Only when one is set, so settings without it read as they did before it existed.
        let tolerances = self.tolerances();
        let max_changed: serde_json::Value = if tolerances.is_empty() {
            super::projects::max_changed(self.project).map_or(serde_json::Value::Null, |t| t.to_string().into())
        } else {
            tolerances.iter().map(|(g, t)| (g.clone(), t.to_string().into())).collect::<serde_json::Map<_, _>>().into()
        };
        if !max_changed.is_null() {
            out["max_changed"] = max_changed;
        }
        if let Some(c) = self.config.as_ref().filter(|c| !c.derived.is_empty()) {
            out["derived"] = serde_json::json!(c.derived);
        }
        out
    }

    /// Whether these settings could hide a change the base build's settings would show: an ignore rule (glob and path,
    /// pattern, PDF text pattern, region or rectangle) or a `derived` source the base didn't have, or a higher threshold
    /// or wider `max_changed` for some glob.
    pub fn hides_more_than(&self, base: &BuildSettings<'_>) -> bool {
        let pairs = |s: &BuildSettings<'_>| -> std::collections::HashSet<(String, String)> {
            s.rules
                .iter()
                .flat_map(|(_, r)| {
                    r.json_paths
                        .iter()
                        .map(|p| (r.snapshots.clone(), format!("json:{p}")))
                        .chain(r.text_patterns.iter().map(|p| (r.snapshots.clone(), format!("text:{p}"))))
                        .chain(r.pdf_text_patterns.iter().map(|p| (r.snapshots.clone(), format!("pdf_text:{p}"))))
                        .chain(r.region.iter().map(|e| (r.snapshots.clone(), format!("region:{e:?}"))))
                        .chain(r.rects.iter().map(|x| (r.snapshots.clone(), format!("rect:{x:?}"))))
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let (base_pairs, base_derived) = (pairs(base), super::derived::pairs(base.config.as_ref()));
        if pairs(self).iter().any(|p| !base_pairs.contains(p))
            || !super::derived::pairs(self.config.as_ref()).is_subset(&base_derived)
        {
            return true;
        }
        let base_threshold = |glob: &str| {
            base.thresholds
                .iter()
                .find(|(_, g, _)| g == glob)
                .or_else(|| base.thresholds.iter().find(|(_, g, _)| g == "**"))
                .map_or(base.project.threshold, |(_, _, t)| *t)
        };
        if self.thresholds.iter().any(|(_, g, t)| *t > base_threshold(g) + f64::EPSILON) {
            return true;
        }
        // Both ways round: a new or larger entry, and an entry removed so that its snapshots fall back to a larger one
        // (a broader glob's, or the project's).
        self.tolerances().iter().any(|(g, t)| t.wider_than(base.tolerance_for_glob(g).as_ref()))
            || base.tolerances().iter().any(|(g, t)| self.tolerance_for_glob(g).is_some_and(|h| h.wider_than(Some(t))))
    }

    /// The tolerance a glob's snapshots get: the file's entry for exactly that glob, else its `**`, else the project's.
    fn tolerance_for_glob(&self, glob: &str) -> Option<MaxChanged> {
        let tolerances = self.tolerances();
        tolerances
            .iter()
            .find(|(g, _)| g == glob)
            .or_else(|| tolerances.iter().find(|(g, _)| g == "**"))
            .map(|(_, t)| *t)
            .or_else(|| super::projects::max_changed(self.project))
    }
}

/// Validate a config a client sent with a new build.
///
/// # Errors
/// A message that starts with `visualci.yml:`.
pub fn validate_config(value: &serde_json::Value) -> Result<serde_json::Value, String> {
    let config = parse_config(value).map_err(|e| format!("visualci.yml: {e}"))?;
    serde_json::to_value(config).map_err(|e| format!("visualci.yml: {e}"))
}

/// Validate a test's own ignore rules (unscoped: they apply to the one snapshot).
///
/// # Errors
/// A message naming the invalid path or pattern.
pub fn validate_own_rules(rules: &IgnoreRules) -> Result<(), String> {
    rules.compile().map(|_| ())
}

/// Every snapshot name the project's suites have now: those in each suite's newest completed CI build on the default
/// branch (with the rows it reads from earlier builds), and in each suite's newest completed build on `branch`.
async fn project_names(project_id: i64, branch: &str) -> laravel::Result<Vec<String>> {
    let rows = db::query!(
        "WITH newest AS ( \
           SELECT DISTINCT ON (b.name, b.branch) b.id FROM builds b JOIN projects pr ON pr.id = b.project_id \
           WHERE b.project_id = {project_id} AND b.state = 'completed' AND b.mode = 'ci' \
             AND b.branch IN (pr.default_branch, {branch}) \
           ORDER BY b.name, b.branch, b.id DESC) \
         SELECT DISTINCT e.name FROM effective_snapshots e JOIN newest n ON n.id = e.build_id \
         WHERE e.platform <> 'visualci' AND e.state <> 'removed'"
    )
    .select()
    .await?;
    rows.iter().map(|r| r.try_get::<String>("name")).collect()
}
