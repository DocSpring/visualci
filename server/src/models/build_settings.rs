//! The settings one build runs with: its `visualci.yml` where the file sets a field, the project's settings
//! otherwise, and a snapshot's own overrides (from the test or the upload) on top.

use serde::Serialize;
use visualci_core::config::{Config, ScopedIgnoreRule};
use visualci_core::snapshot_text::{CompiledRules, IgnoreRules};

use super::{builds, projects, snapshots};

pub struct BuildSettings<'a> {
    pub project: &'a projects::Model,
    /// The build's `visualci.yml`, when it was sent one.
    pub config: Option<Config>,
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

impl<'a> BuildSettings<'a> {
    pub fn new(project: &'a projects::Model, build: &builds::Model) -> Self {
        // The config was validated when the build was created; one that no longer parses (a later, stricter version)
        // is treated as absent rather than failing the build.
        let config = build.config.as_ref().and_then(|v| {
            Config::from_json(v)
                .inspect_err(|e| tracing::warn!(build = build.id, error = %e, "stored config no longer validates"))
                .ok()
        });
        Self { project, config }
    }

    /// The scoped ignore rules in force: the file's when it has `ignore`, else the project's.
    pub fn scoped_rules(&self) -> (Source, Vec<ScopedIgnoreRule>) {
        match self.config.as_ref().and_then(|c| c.ignore.clone()) {
            Some(rules) => (Source::File, rules),
            None => (Source::Project, self.project.ignore_rules()),
        }
    }

    /// Every ignore rule that applies to a snapshot, with its source.
    pub fn applied_rules(&self, snapshot: &snapshots::Model) -> Vec<AppliedRule> {
        let (source, rules) = self.scoped_rules();
        let mut out: Vec<AppliedRule> = rules
            .into_iter()
            .filter(|r| r.applies_to(&snapshot.name))
            .map(|r| AppliedRule {
                source,
                snapshots: Some(r.snapshots),
                json_paths: r.json_paths,
                text_patterns: r.text_patterns,
            })
            .collect();
        let own = snapshot.own_ignore_rules();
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

    /// The ignore rules for a snapshot, merged and parsed. They're applied to both sides of the comparison, so a newly
    /// ignored value stops showing as a change without approving the baseline again.
    pub fn compiled_rules(&self, snapshot: &snapshots::Model) -> CompiledRules {
        let mut merged = IgnoreRules::default();
        for r in self.applied_rules(snapshot) {
            merged.json_paths.extend(r.json_paths);
            merged.text_patterns.extend(r.text_patterns);
        }
        merged.compile().unwrap_or_else(|e| {
            tracing::warn!(snapshot = snapshot.id, error = %e, "invalid ignore rules");
            CompiledRules::default()
        })
    }

    /// Diff options for a snapshot: its own threshold, else the file's for its name, else the project's.
    pub fn diff_options(&self, snapshot: &snapshots::Model) -> visualci_core::diff::DiffOptions {
        let threshold =
            snapshot.threshold.or_else(|| self.config.as_ref().and_then(|c| c.threshold_for(&snapshot.name)));
        self.project.diff_options(threshold, snapshot.ignore_anti_aliasing)
    }

    /// The render cache key for a document: the snapshot's engine, else the file's, else the project's, at the file's
    /// DPI or the project's.
    pub fn renderer_key(&self, engine: Option<&str>, renderer_version: &str) -> String {
        let pdf = self.config.as_ref().and_then(|c| c.pdf.as_ref());
        let engine = engine
            .map(str::to_string)
            .or_else(|| pdf.and_then(|p| p.engine).map(|e| e.as_str().to_string()))
            .unwrap_or_else(|| self.project.renderer.clone());
        let dpi = pdf.and_then(|p| p.dpi).unwrap_or(self.project.dpi);
        projects::renderer_key(&engine, dpi, renderer_version)
    }

    /// The CI mode: the file's, else the project's.
    pub fn ci_mode(&self) -> &str {
        self.config.as_ref().and_then(|c| c.ci_mode).map_or(self.project.ci_mode.as_str(), |m| m.as_str())
    }
}

/// Validate a config a client sent with a new build.
///
/// # Errors
/// A message that starts with `visualci.yml:`.
pub fn validate_config(value: &serde_json::Value) -> Result<serde_json::Value, String> {
    let config = Config::from_json(value).map_err(|e| format!("visualci.yml: {e}"))?;
    serde_json::to_value(config).map_err(|e| format!("visualci.yml: {e}"))
}

/// Validate a test's own ignore rules (unscoped: they apply to the one snapshot).
///
/// # Errors
/// A message naming the invalid path or pattern.
pub fn validate_own_rules(rules: &IgnoreRules) -> Result<(), String> {
    rules.compile().map(|_| ())
}
