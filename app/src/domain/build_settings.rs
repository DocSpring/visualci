//! The settings one build runs with: its `visualci.yml` where the file sets a field, the project's settings
//! otherwise, and a snapshot's own overrides (from the test or the upload) on top.
//!
//! The file may change settings, but not quietly loosen review: its `ci_mode` can only tighten the project's, and a
//! file that hides more than its base build's did (new or wider ignore rules, a higher threshold) makes the build
//! show a "visualci.yml" change that has to be approved (see `hides_more_than`).

use globset::GlobMatcher;
use serde::Serialize;
use visualci_core::config::{self, Config, ImageMask, ScopedIgnoreRule, Threshold};
use visualci_core::snapshot_text::{CompiledRules, IgnoreRules};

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

impl<'a> BuildSettings<'a> {
    pub fn new(project: &'a Project, build: &Build) -> Self {
        // The config was validated when the build was created; one that no longer parses (a later, stricter version)
        // is treated as absent rather than failing the build.
        let config = build.config.as_ref().and_then(|v| {
            Config::from_json(v)
                .inspect_err(|e| tracing::warn!(build = build.id, error = %e, "stored config no longer validates"))
                .ok()
        });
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

    /// The file's threshold for a snapshot name: the longest matching glob's.
    fn file_threshold(&self, name: &str) -> Option<f64> {
        self.thresholds.iter().filter(|(m, _, _)| m.is_match(name)).max_by_key(|(_, g, _)| g.len()).map(|(_, _, t)| *t)
    }

    /// Diff options for a snapshot: its own threshold, else the file's for its name, else the project's.
    pub fn diff_options(&self, snapshot: &Snapshot) -> visualci_core::diff::DiffOptions {
        let threshold = snapshot.threshold.or_else(|| self.file_threshold(&snapshot.name));
        super::projects::diff_options(self.project, threshold, snapshot.ignore_anti_aliasing)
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
        super::projects::renderer_key(&engine, dpi, renderer_version)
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
        serde_json::json!({
            "ignore": self.rules.iter().map(|(_, r)| r).collect::<Vec<_>>(),
            "ignore_from": self.source,
            "threshold": threshold,
        })
    }

    /// Whether these settings could hide a change the base build's settings would show: an ignore rule (glob and path,
    /// pattern, region or rectangle) the base didn't have, or a higher threshold for some glob.
    pub fn hides_more_than(&self, base: &BuildSettings<'_>) -> bool {
        let pairs = |s: &BuildSettings<'_>| -> std::collections::HashSet<(String, String)> {
            s.rules
                .iter()
                .flat_map(|(_, r)| {
                    r.json_paths
                        .iter()
                        .map(|p| (r.snapshots.clone(), format!("json:{p}")))
                        .chain(r.text_patterns.iter().map(|p| (r.snapshots.clone(), format!("text:{p}"))))
                        .chain(r.region.iter().map(|e| (r.snapshots.clone(), format!("region:{e:?}"))))
                        .chain(r.rects.iter().map(|x| (r.snapshots.clone(), format!("rect:{x:?}"))))
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let base_pairs = pairs(base);
        if pairs(self).iter().any(|p| !base_pairs.contains(p)) {
            return true;
        }
        let base_threshold = |glob: &str| {
            base.thresholds
                .iter()
                .find(|(_, g, _)| g == glob)
                .or_else(|| base.thresholds.iter().find(|(_, g, _)| g == "**"))
                .map_or(base.project.threshold, |(_, _, t)| *t)
        };
        self.thresholds.iter().any(|(_, g, t)| *t > base_threshold(g) + f64::EPSILON)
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
