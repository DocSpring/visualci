//! `visualci.yml`: a project's settings kept in its repository and sent with every build.
//!
//! Each build uses its own commit's file, so a pull request's change to it applies to that pull request's builds and
//! reaches the default branch when it merges. Fields left out fall back to the project's settings on the server.
//!
//! Ignore rules always name the snapshots they apply to (a glob); there are no global rules. In a glob, `*` matches
//! within one path segment and `**` across segments: `api/**/*.json`.

use std::collections::BTreeMap;

use globset::{GlobBuilder, GlobMatcher};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::snapshot_text::{Format, IgnoreRules};

/// The file names the CLI looks for, in order, from the working directory up.
pub const FILE_NAMES: &[&str] = &["visualci.yml", ".visualci.yml", "visualci.yaml", ".visualci.yaml"];

/// At most this many JSON paths and patterns across all ignore rules.
pub const MAX_IGNORE_RULES: usize = 200;

/// The contents of `visualci.yml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(
    title = "visualci.yml",
    description = "VisualCI settings for a repository. See https://visualci.com/docs/reference/config/"
)]
pub struct Config {
    /// The project, as `organization/project`. Informational: the token decides the project, and the CLI warns when
    /// they differ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Values that change on every run, replaced with `[ignored]` before text snapshots are compared. Each rule names
    /// the snapshots it applies to. When the file has `ignore`, the project's own rules aren't used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore: Option<Vec<ScopedIgnoreRule>>,
    /// The diff threshold, 0 to 1: 0 compares exactly; above 0 it's a perceptual colour threshold. One number for every
    /// snapshot, or a map of snapshot globs to thresholds, where the longest matching glob wins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<Threshold>,
    /// How PDFs are rendered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pdf: Option<PdfConfig>,
    /// What CI is told: `review` (pass, and hold the pull request's check until an agent approves), `strict` (fail on
    /// unapproved changes) or `wait` (`finalize --wait` waits for a decision).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_mode: Option<CiMode>,
    /// Large suites: names are grouped for group hashes by their first this many path segments (by default, all but
    /// the last two). A group whose snapshots match their baselines isn't sent again (sc-8868).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_depth: Option<u32>,
    /// What a bare `visualci upload` sends.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uploads: Vec<Upload>,
    /// Screenshots to publish: their approved default-branch versions are served at public URLs and in an embeddable
    /// gallery. Nothing is public unless a group includes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery: Option<Gallery>,
}

/// At most this many gallery groups.
pub const MAX_GALLERY_GROUPS: usize = 50;

/// The public gallery: named groups of screenshots.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Gallery {
    /// The groups, shown as tabs in this order.
    pub groups: Vec<GalleryGroup>,
}

/// One group of the gallery: the screenshots whose names match its globs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryGroup {
    /// The group's name, unique in the gallery: `iOS`, `Web`.
    pub name: String,
    /// A longer title to show, when the name isn't enough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Snapshot globs: `ios/**`, `screenshots/**/1440-*`.
    pub include: Vec<String>,
}

impl Gallery {
    /// The first group whose globs match the snapshot's name. A glob that doesn't parse matches nothing (the file is
    /// validated when it's sent).
    pub fn group_of(&self, name: &str) -> Option<&GalleryGroup> {
        self.groups.iter().find(|g| g.include.iter().any(|i| glob(i).is_ok_and(|m| m.is_match(name))))
    }

    /// # Errors
    /// A message naming the first problem.
    pub fn validate(&self) -> Result<(), String> {
        if self.groups.is_empty() {
            return Err("gallery.groups: name at least one group, or leave gallery out".into());
        }
        if self.groups.len() > MAX_GALLERY_GROUPS {
            return Err(format!("gallery.groups: at most {MAX_GALLERY_GROUPS}"));
        }
        let mut names = std::collections::HashSet::new();
        for (i, g) in self.groups.iter().enumerate() {
            let name = g.name.trim();
            if name.is_empty() || name.len() > 60 {
                return Err(format!("gallery.groups[{i}]: name is required, at most 60 characters"));
            }
            if !names.insert(name.to_lowercase()) {
                return Err(format!("gallery.groups[{i}]: another group is already called {name:?}"));
            }
            if g.title.as_ref().is_some_and(|t| t.len() > 200) {
                return Err(format!("gallery.groups[{i}]: title is at most 200 characters"));
            }
            if g.include.is_empty() || g.include.len() > 50 {
                return Err(format!("gallery.groups[{i}]: include 1 to 50 snapshot globs"));
            }
            for pattern in &g.include {
                glob(pattern).map_err(|e| format!("gallery.groups[{i}]: {e}"))?;
            }
        }
        Ok(())
    }
}

/// An ignore rule for the snapshots whose names match a glob.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopedIgnoreRule {
    /// The snapshots this rule applies to, as a glob over snapshot names: `api/invoices/**`, `emails/*.html`.
    pub snapshots: String,
    /// JSON paths whose values are ignored: `$.generated_at`, `$.items[*].id`, `$..request_id`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub json_paths: Vec<String>,
    /// Regular expressions; matching text is ignored in every text format.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_patterns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Threshold {
    /// One threshold for every snapshot.
    All(f64),
    /// Thresholds by snapshot glob: `{ "screenshots/**": 0.1, "pdfs/**": 0 }`.
    ByGlob(BTreeMap<String, f64>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PdfConfig {
    /// The render engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<PdfEngine>,
    /// Render resolution, 36 to 600.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpi: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PdfEngine {
    Pdfbox,
    Mutool,
}

impl PdfEngine {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdfbox => "pdfbox",
            Self::Mutool => "mutool",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CiMode {
    Review,
    Strict,
    Wait,
}

impl CiMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::Strict => "strict",
            Self::Wait => "wait",
        }
    }
}

/// Files a bare `visualci upload` sends.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    /// A file or directory, relative to the file's directory.
    pub path: String,
    /// Read a test framework's snapshot files: `jest`, `vitest`, `insta`, `syrupy`, `rspec` or `auto`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Added before every snapshot name from this path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    /// How text files are compared: `text`, `json` or `html`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Keep each file's extension in its snapshot name (`emails/welcome.html`), so files that differ only by their
    /// extension (`welcome.html` and `welcome.txt`) are different snapshots.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_extension: bool,
}

/// A glob over snapshot names: `*` stays within a segment, `**` crosses them.
///
/// # Errors
/// A message when the glob doesn't parse.
pub fn glob(pattern: &str) -> Result<GlobMatcher, String> {
    if pattern.trim().is_empty() {
        return Err("a snapshot glob can't be empty".into());
    }
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
        .map(|g| g.compile_matcher())
        .map_err(|e| format!("glob {pattern:?}: {e}"))
}

impl ScopedIgnoreRule {
    /// # Errors
    /// A message naming the problem.
    pub fn validate(&self) -> Result<(), String> {
        if self.snapshots.trim().is_empty() {
            return Err("every ignore rule names the snapshots it applies to in `snapshots` (a glob such as \
                        `api/**`); rules without one aren't allowed"
                .into());
        }
        glob(&self.snapshots)?;
        if self.json_paths.is_empty() && self.text_patterns.is_empty() {
            return Err(format!("the ignore rule for {:?} has no json_paths or text_patterns", self.snapshots));
        }
        IgnoreRules { json_paths: self.json_paths.clone(), text_patterns: self.text_patterns.clone() }
            .compile()
            .map(|_| ())
            .map_err(|e| format!("the ignore rule for {:?}: {e}", self.snapshots))
    }

    /// Whether this rule applies to the named snapshot. A glob that doesn't parse matches nothing (rules are validated
    /// when they're saved).
    pub fn applies_to(&self, name: &str) -> bool {
        glob(&self.snapshots).is_ok_and(|g| g.is_match(name))
    }
}

/// Whether a relative path stays inside its root: not absolute, and no `..` that climbs above it.
fn stays_inside(path: &str) -> bool {
    let path = path.replace('\\', "/");
    if path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') {
        return false;
    }
    let mut depth = 0i32;
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => depth += 1,
        }
    }
    true
}

/// Validate a list of scoped ignore rules.
///
/// # Errors
/// A message naming the first invalid rule (numbered from 1).
pub fn validate_ignore_rules(rules: &[ScopedIgnoreRule]) -> Result<(), String> {
    let total: usize = rules.iter().map(|r| r.json_paths.len() + r.text_patterns.len()).sum();
    if total > MAX_IGNORE_RULES {
        return Err(format!("at most {MAX_IGNORE_RULES} JSON paths and patterns in all"));
    }
    for (i, rule) in rules.iter().enumerate() {
        rule.validate().map_err(|e| format!("ignore rule {}: {e}", i + 1))?;
    }
    Ok(())
}

/// The JSON paths and patterns of every rule that applies to the named snapshot, merged.
pub fn rules_for(rules: &[ScopedIgnoreRule], name: &str) -> IgnoreRules {
    let mut out = IgnoreRules::default();
    for rule in rules.iter().filter(|r| r.applies_to(name)) {
        out.json_paths.extend(rule.json_paths.iter().cloned());
        out.text_patterns.extend(rule.text_patterns.iter().cloned());
    }
    out
}

impl Threshold {
    /// The threshold for the named snapshot: the single value, or the longest matching glob's.
    pub fn for_snapshot(&self, name: &str) -> Option<f64> {
        match self {
            Self::All(t) => Some(*t),
            Self::ByGlob(map) => map
                .iter()
                .filter(|(g, _)| glob(g).is_ok_and(|m| m.is_match(name)))
                .max_by_key(|(g, _)| g.len())
                .map(|(_, t)| *t),
        }
    }
}

impl Config {
    /// Parse JSON (what the server receives) and validate it.
    ///
    /// # Errors
    /// A message naming the problem.
    pub fn from_json(value: &serde_json::Value) -> Result<Self, String> {
        let config: Self = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        config.validate()?;
        Ok(config)
    }

    /// # Errors
    /// A message naming the first problem.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(p) = &self.project
            && (p.len() > 200 || p.split('/').count() != 2)
        {
            return Err(format!("project must be organization/project, not {p:?}"));
        }
        if let Some(rules) = &self.ignore {
            validate_ignore_rules(rules)?;
        }
        let in_range = |t: f64| (0.0..=1.0).contains(&t);
        match &self.threshold {
            Some(Threshold::All(t)) if !in_range(*t) => return Err("threshold must be between 0 and 1".into()),
            Some(Threshold::ByGlob(map)) => {
                for (g, t) in map {
                    glob(g).map_err(|e| format!("threshold: {e}"))?;
                    if !in_range(*t) {
                        return Err(format!("threshold for {g:?} must be between 0 and 1"));
                    }
                }
            }
            _ => {}
        }
        if let Some(dpi) = self.pdf.as_ref().and_then(|p| p.dpi)
            && !(36..=600).contains(&dpi)
        {
            return Err("pdf.dpi must be 36 to 600".into());
        }
        if let Some(gallery) = &self.gallery {
            gallery.validate()?;
        }
        for (i, u) in self.uploads.iter().enumerate() {
            if u.path.trim().is_empty() {
                return Err(format!("uploads[{i}]: path is required"));
            }
            if !stays_inside(&u.path) {
                return Err(format!("uploads[{i}]: path {:?} must be relative and stay inside the repository", u.path));
            }
            if let Some(f) = &u.from
                && f != "auto"
                && crate::adapters::Framework::parse(f).is_none()
            {
                return Err(format!("uploads[{i}]: unknown framework {f:?}"));
            }
            if let Some(f) = &u.format
                && Format::parse(f).is_none()
            {
                return Err(format!("uploads[{i}]: format must be one of {:?}", Format::ALL));
            }
        }
        Ok(())
    }

    /// The ignore rules the file sets for the named snapshot, or `None` when the file has no `ignore` (the project's
    /// rules apply then).
    pub fn ignore_rules_for(&self, name: &str) -> Option<IgnoreRules> {
        self.ignore.as_deref().map(|rules| rules_for(rules, name))
    }

    /// The threshold the file sets for the named snapshot.
    pub fn threshold_for(&self, name: &str) -> Option<f64> {
        self.threshold.as_ref().and_then(|t| t.for_snapshot(name))
    }

    /// The JSON Schema for the file.
    pub fn json_schema() -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(Config)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gallery_groups_match_by_glob_and_are_checked() {
        let config = Config::from_json(&json!({ "gallery": { "groups": [
            { "name": "iOS", "include": ["ios/**"] },
            { "name": "Web", "title": "In the browser", "include": ["screenshots/**/1440-*"] },
        ] } }))
        .unwrap();
        let gallery = config.gallery.unwrap();
        assert_eq!(gallery.group_of("ios/home/dark").map(|g| g.name.as_str()), Some("iOS"));
        assert_eq!(gallery.group_of("screenshots/app/1440-light").map(|g| g.name.as_str()), Some("Web"));
        assert_eq!(gallery.group_of("screenshots/app/390-light"), None);
        for (bad, why) in [
            (json!({ "groups": [] }), "at least one group"),
            (json!({ "groups": [{ "name": "", "include": ["a"] }] }), "name is required"),
            (json!({ "groups": [{ "name": "A", "include": [] }] }), "1 to 50"),
            (
                json!({ "groups": [{ "name": "A", "include": ["a"] }, { "name": "a", "include": ["b"] }] }),
                "already called",
            ),
            (json!({ "groups": [{ "name": "A", "include": ["a{"] }] }), "glob"),
        ] {
            let e = Config::from_json(&json!({ "gallery": bad })).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
        }
    }

    fn rule(glob: &str, path: &str) -> ScopedIgnoreRule {
        ScopedIgnoreRule { snapshots: glob.into(), json_paths: vec![path.into()], text_patterns: vec![] }
    }

    #[test]
    fn parses_the_documented_example() {
        let c = Config::from_json(&json!({
            "project": "docspring/pdf-acceptance",
            "ignore": [
                {"snapshots": "api/invoices/**", "json_paths": ["$.generated_at", "$.items[*].id"]},
                {"snapshots": "emails/*.html", "text_patterns": ["Sent \\d{4}-\\d{2}-\\d{2}"]}
            ],
            "threshold": {"screenshots/**": 0.1, "pdfs/**": 0},
            "pdf": {"engine": "pdfbox", "dpi": 140},
            "ci_mode": "review",
            "uploads": [{"path": "spec/artifacts"}, {"from": "auto", "path": "src"}, {"path": "./a/../b"}]
        }))
        .unwrap();
        assert_eq!(c.ci_mode, Some(CiMode::Review));
        assert_eq!(c.pdf.unwrap().engine, Some(PdfEngine::Pdfbox));
        assert_eq!(c.uploads.len(), 3);
    }

    #[test]
    fn every_ignore_rule_needs_a_scope() {
        let e = Config::from_json(&json!({"ignore": [{"json_paths": ["$.a"]}]})).unwrap_err();
        assert!(e.contains("snapshots"), "{e}");
        let e = Config::from_json(&json!({"ignore": [{"snapshots": " ", "json_paths": ["$.a"]}]})).unwrap_err();
        assert!(e.contains("names the snapshots"), "{e}");
        let e = Config::from_json(&json!({"ignore": [{"snapshots": "a/**"}]})).unwrap_err();
        assert!(e.contains("no json_paths"), "{e}");
    }

    #[test]
    fn rejects_bad_values() {
        for (value, needle) in [
            (json!({"threshold": 2}), "threshold"),
            (json!({"threshold": {"a/[": 0.1}}), "glob"),
            (json!({"pdf": {"dpi": 10}}), "dpi"),
            (json!({"pdf": {"engine": "chrome"}}), "unknown variant"),
            (json!({"ci_mode": "maybe"}), "unknown variant"),
            (json!({"ignore": [{"snapshots": "a/**", "json_paths": ["$.a["]}]}), "JSON path"),
            (json!({"uploads": [{"path": "x", "from": "nope"}]}), "framework"),
            (json!({"thresold": 0.1}), "unknown field"),
            (json!({"project": "just-one"}), "organization/project"),
            (json!({"uploads": [{"path": "/etc"}]}), "inside the repository"),
            (json!({"uploads": [{"path": "a/../../b"}]}), "inside the repository"),
            (json!({"ignore": [{"snapshots": "a/**", "text_patterns": [""]}]}), "can't be empty"),
            (json!({"ignore": [{"snapshots": "a/**", "json_paths": ["$.a"], "paths": ["$.b"]}]}), "unknown field"),
        ] {
            let e = Config::from_json(&value).unwrap_err();
            assert!(e.contains(needle), "{value}: {e}");
        }
    }

    #[test]
    fn rules_apply_by_glob() {
        let rules = vec![rule("api/invoices/**", "$.a"), rule("api/*/log.json", "$.b"), rule("emails/*.html", "$.c")];
        assert_eq!(rules_for(&rules, "api/invoices/2026/one").json_paths, vec!["$.a"]);
        assert_eq!(rules_for(&rules, "api/users/log.json").json_paths, vec!["$.b"]);
        // `*` doesn't cross a slash.
        assert!(rules_for(&rules, "emails/en/welcome.html").is_empty());
        assert!(rules_for(&rules, "other").is_empty());
        let c = Config { ignore: Some(rules), ..Default::default() };
        assert_eq!(c.ignore_rules_for("emails/welcome.html").unwrap().json_paths, vec!["$.c"]);
        assert_eq!(Config::default().ignore_rules_for("x"), None);
    }

    #[test]
    fn the_longest_matching_threshold_glob_wins() {
        let c =
            Config::from_json(&json!({"threshold": {"**": 0.05, "screenshots/**": 0.1, "screenshots/maps/**": 0.3}}))
                .unwrap();
        assert_eq!(c.threshold_for("screenshots/maps/nz"), Some(0.3));
        assert_eq!(c.threshold_for("screenshots/home"), Some(0.1));
        assert_eq!(c.threshold_for("pdfs/a"), Some(0.05));
        let c = Config::from_json(&json!({"threshold": {"screenshots/**": 0.1}})).unwrap();
        assert_eq!(c.threshold_for("pdfs/a"), None);
        let c = Config::from_json(&json!({"threshold": 0})).unwrap();
        assert_eq!(c.threshold_for("anything"), Some(0.0));
    }

    #[test]
    fn schema_lists_the_fields() {
        let schema = Config::json_schema().to_string();
        for field in ["ignore", "threshold", "pdf", "ci_mode", "uploads", "snapshots"] {
            assert!(schema.contains(field), "{field}");
        }
    }
}
