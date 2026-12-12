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
    /// Whether pixels that look like anti-aliasing count as changes: `ignore` or `count`. One value for every snapshot,
    /// or a map of snapshot globs to values, where the longest matching glob wins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_aliasing: Option<crate::anti_aliasing::AntiAliasingRule>,
    /// How much of a page may change and still count as unchanged (shown as within tolerance): `200px` or `0.5%` of
    /// the page, after the threshold and masks. One value, or a map of snapshot globs to values (the longest wins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_changed: Option<crate::tolerance::Tolerance>,
    /// A document's pages to compare (`1-3,last`), or a map of snapshot globs to them: the longest wins. Unset, all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pages: Option<crate::page_selection::PageSelection>,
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
    /// Snapshots that are pictures of other snapshots (a landing page showing the app's screens): a change to one
    /// settles once the snapshots it shows are approved, when every changed pixel lies inside where they're drawn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived: Vec<crate::derived::Derived>,
    /// Local VisualCI: where the committed reference files and `visualci verify`'s results live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<crate::local::LocalConfig>,
}

/// At most this many gallery groups.
pub const MAX_GALLERY_GROUPS: usize = 50;

/// The public gallery: named groups of screenshots.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Gallery {
    /// The groups, shown as tabs in this order.
    pub groups: Vec<GalleryGroup>,
    /// The environment whose screenshots it publishes: `ci` (the default), or the one a laptop or other machine pushes
    /// with `visualci publish --environment <name>`. Lowercase letters, digits and dashes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    /// A title and a description for the screenshots it publishes, by a snapshot's name or a glob over names (an exact
    /// name wins, then the longest glob): `web/billing-*: { title: Billing, description: Plans and credits. }`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub entries: crate::gallery_entries::Entries,
    /// Fail a build that sends a screenshot the gallery publishes with no title in `entries`, instead of warning.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strict: bool,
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
    /// Publish the PDFs its globs match too, each as the file and its page images. Off by default, so a glob written
    /// for screenshots never publishes a project's PDFs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pdfs: bool,
}

/// The environment a gallery publishes when it names none.
pub const GALLERY_ENVIRONMENT: &str = "ci";

impl Gallery {
    /// The environment whose screenshots it publishes.
    #[must_use]
    pub fn environment(&self) -> &str {
        self.environment.as_deref().unwrap_or(GALLERY_ENVIRONMENT)
    }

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
        if let Some(env) = &self.environment {
            let ok = !env.is_empty()
                && env.len() <= 40
                && !env.starts_with('-')
                && env.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
            if !ok {
                return Err("gallery.environment: lowercase letters, digits and dashes, at most 40 (ci, laptop)".into());
            }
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
        crate::gallery_entries::validate(&self.entries)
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
    /// PDFs: regular expressions; where text matching one is drawn on a page, base and head alike, the pixels aren't
    /// compared, and the text drops out of the page's text diff. Each match stays within one line of text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pdf_text_patterns: Vec<String>,
    /// Images: bands along the image's edges whose pixels aren't compared, in pixels of the image: `{ bottom: 150 }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<Edges>,
    /// Images: rectangles whose pixels aren't compared, in pixels of the image from its top-left corner.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rects: Vec<Rect>,
}

/// At most this many masked areas (edge bands and rectangles) across all ignore rules.
pub const MAX_MASKED_AREAS: usize = 100;
/// The largest coordinate or size a mask may name, in pixels.
pub const MAX_MASK_PIXELS: u32 = 100_000;

/// Bands along an image's edges, each the given number of pixels deep.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edges {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<u32>,
}

/// A rectangle in an image's pixels, from its top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// The parts of an image left out of its diff: every edge band and rectangle of the ignore rules that apply to a
/// snapshot. Resolved to pixels against each diff's canvas, since an edge band depends on the image's size.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageMask {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<Edges>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rects: Vec<Rect>,
    /// PDF pages: where a rule's `pdf_text_patterns` matched the page's text ([`crate::pdf_text`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text: Vec<crate::pdf_text::TextMask>,
}

impl ImageMask {
    pub fn is_empty(&self) -> bool {
        self.edges.is_empty() && self.rects.is_empty() && self.text.is_empty()
    }

    /// Add a rule's areas.
    pub fn add(&mut self, rule: &ScopedIgnoreRule) {
        self.edges.extend(rule.region);
        self.rects.extend(rule.rects.iter().copied());
    }

    /// A short hash of the mask, for diff cache keys; `None` when it's empty.
    pub fn key(&self) -> Option<String> {
        (!self.is_empty()).then(|| {
            let json = serde_json::to_string(self).unwrap_or_default();
            crate::sha256_hex(json.as_bytes())[..16].to_string()
        })
    }

    /// The masked areas as rectangles inside a `width` × `height` canvas: an edge band is the band along that edge,
    /// and a rectangle is clipped to the canvas. Areas that fall outside it are left out.
    pub fn resolve(&self, width: u32, height: u32) -> Vec<crate::diff::Region> {
        self.resolve_labelled(width, height).into_iter().map(|(r, _)| r).collect()
    }

    /// [`Self::resolve`], each area with the pattern that made it (`""` for an edge band or a rectangle).
    pub fn resolve_labelled(&self, width: u32, height: u32) -> Vec<(crate::diff::Region, String)> {
        use crate::diff::Region;
        let mut out = Vec::new();
        let mut push = |x: u32, y: u32, w: u32, h: u32, label: &str| {
            if x >= width || y >= height {
                return;
            }
            let (w, h) = (w.min(width - x), h.min(height - y));
            if w > 0 && h > 0 {
                out.push((Region { x, y, width: w, height: h }, label.to_string()));
            }
        };
        for e in &self.edges {
            if let Some(d) = e.top {
                push(0, 0, width, d, "");
            }
            if let Some(d) = e.bottom {
                let d = d.min(height);
                push(0, height - d, width, d, "");
            }
            if let Some(d) = e.left {
                push(0, 0, d, height, "");
            }
            if let Some(d) = e.right {
                let d = d.min(width);
                push(width - d, 0, d, height, "");
            }
        }
        for r in &self.rects {
            push(r.x, r.y, r.width, r.height, "");
        }
        for t in &self.text {
            push(t.x, t.y, t.width, t.height, &t.pattern);
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Threshold {
    /// One threshold for every snapshot.
    All(f64),
    /// Thresholds by snapshot glob: `{ "screenshots/**": 0.1, "pdfs/**": 0 }`.
    ByGlob(BTreeMap<String, f64>),
}

/// Read through `serde_json::Value`, not as an untagged enum: with serde_json's `arbitrary_precision` on (the server's
/// dependencies turn it on), an untagged enum sees a number as a private map and matches neither variant, so a stored
/// `threshold: 0.1` stopped validating on the server.
impl<'de> Deserialize<'de> for Threshold {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        fn float<E: Error>(v: &serde_json::Value) -> Result<f64, E> {
            v.as_f64().ok_or_else(|| E::custom(format!("a threshold is a number, not {v}")))
        }
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::Object(map) => {
                map.iter().map(|(glob, v)| Ok((glob.clone(), float(v)?))).collect::<Result<_, _>>().map(Self::ByGlob)
            }
            v => float(&v).map(Self::All),
        }
    }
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
    /// The folder this path's snapshot names go in (`screenshots` names `home.png` `screenshots/home`); a prefix that
    /// ends in `/`, `-`, `_` or `.` is kept as written (`v2-` names it `v2-home`).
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

/// The value of the longest glob in `map` that matches the snapshot `name` (by its length in characters), as
/// `threshold`, `anti_aliasing` and `max_changed` choose. A glob that doesn't compile matches nothing.
pub fn longest_match<'a, T>(map: &'a BTreeMap<String, T>, name: &str) -> Option<&'a T> {
    map.iter().filter(|(g, _)| glob(g).is_ok_and(|m| m.is_match(name))).max_by_key(|(g, _)| g.len()).map(|(_, v)| v)
}

/// One value for every snapshot (`Ok`), or values by snapshot glob (`Err`).
pub type OneOrByGlob<T> = Result<T, BTreeMap<String, T>>;

/// A setting that's one value or a map of snapshot globs to values, read through `serde_json::Value` (see
/// [`Threshold`]'s reader): `Ok(Ok(value))` or `Ok(Err(map))`, each value read with `one`.
///
/// # Errors
/// `one`'s, or the deserializer's.
pub fn one_or_by_glob<'de, D: serde::Deserializer<'de>, T>(
    d: D,
    one: impl Fn(&serde_json::Value) -> Result<T, String>,
) -> Result<OneOrByGlob<T>, D::Error> {
    use serde::de::Error;
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Object(map) => map
            .iter()
            .map(|(glob, v)| Ok((glob.clone(), one(v).map_err(D::Error::custom)?)))
            .collect::<Result<_, _>>()
            .map(Err),
        v => one(&v).map(Ok).map_err(D::Error::custom),
    }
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
        let parts = [self.json_paths.len(), self.text_patterns.len(), self.pdf_text_patterns.len(), self.rects.len()];
        if parts.iter().all(|n| *n == 0) && self.region.is_none() {
            return Err(format!(
                "the ignore rule for {:?} ignores nothing: give json_paths or text_patterns (text snapshots), \
                 pdf_text_patterns (PDFs), or region or rects (images)",
                self.snapshots
            ));
        }
        let rule = |e: String| format!("the ignore rule for {:?}: {e}", self.snapshots);
        let in_range = |v: u32| (1..=MAX_MASK_PIXELS).contains(&v);
        if let Some(e) = &self.region {
            let sides = [e.top, e.bottom, e.left, e.right];
            if sides.iter().all(Option::is_none) {
                return Err(rule("region names no edge: give top, bottom, left or right, in pixels".into()));
            }
            if sides.into_iter().flatten().any(|v| !in_range(v)) {
                return Err(rule(format!("region's top, bottom, left and right are 1 to {MAX_MASK_PIXELS} pixels")));
            }
        }
        for (i, r) in self.rects.iter().enumerate() {
            if !in_range(r.width) || !in_range(r.height) || r.x > MAX_MASK_PIXELS || r.y > MAX_MASK_PIXELS {
                return Err(rule(format!(
                    "rects[{i}]: width and height are 1 to {MAX_MASK_PIXELS} pixels, and x and y at most \
                     {MAX_MASK_PIXELS}"
                )));
            }
        }
        IgnoreRules { json_paths: self.json_paths.clone(), text_patterns: self.text_patterns.clone() }
            .compile()
            .map(|_| ())
            .map_err(rule)?;
        crate::pdf_text::compile(&self.pdf_text_patterns)
            .map(|_| ())
            .map_err(|e| rule(format!("pdf_text_patterns: {e}")))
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
    let total: usize =
        rules.iter().map(|r| r.json_paths.len() + r.text_patterns.len() + r.pdf_text_patterns.len()).sum();
    if total > MAX_IGNORE_RULES {
        return Err(format!("at most {MAX_IGNORE_RULES} JSON paths and patterns in all"));
    }
    let areas: usize = rules.iter().map(|r| usize::from(r.region.is_some()) + r.rects.len()).sum();
    if areas > MAX_MASKED_AREAS {
        return Err(format!("at most {MAX_MASKED_AREAS} regions and rects in all"));
    }
    for (i, rule) in rules.iter().enumerate() {
        rule.validate().map_err(|e| format!("ignore rule {}: {e}", i + 1))?;
    }
    Ok(())
}

/// The masked areas of every rule that applies to the named snapshot, merged.
pub fn mask_for(rules: &[ScopedIgnoreRule], name: &str) -> ImageMask {
    let mut out = ImageMask::default();
    for rule in rules.iter().filter(|r| r.applies_to(name)) {
        out.add(rule);
    }
    out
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

/// serde names an unknown top-level field without its line (a nested one has it): add the line of the first key by
/// that name.
fn with_key_line(message: String, text: &str) -> String {
    if message.contains(" at line ") {
        return message;
    }
    let Some(key) = message.strip_prefix("unknown field `").and_then(|rest| rest.split('`').next()) else {
        return message;
    };
    let line = text.lines().position(|l| {
        let l = l.trim_start().trim_start_matches("- ");
        l.strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with(':'))
    });
    match (line, message.split_once(", expected")) {
        (Some(n), Some((head, tail))) => format!("{head} at line {}, expected{tail}", n + 1),
        (Some(n), None) => format!("{message} at line {}", n + 1),
        (None, _) => message,
    }
}

impl Config {
    /// Parse visualci.yml's text and validate it: what `visualci config check` and the MCP server's `check_config`
    /// both answer, so the two can't disagree. An empty file is the defaults.
    ///
    /// # Errors
    /// A message naming the problem: serde's, with its line and column, for YAML that doesn't parse or a field it
    /// doesn't know; [`Config::validate`]'s for a value that breaks a rule.
    pub fn from_yaml(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        serde_norway::from_str::<Self>(text).map_err(|e| with_key_line(e.to_string(), text))?.validated()
    }

    /// Parse JSON (what the server receives) and validate it.
    ///
    /// # Errors
    /// A message naming the problem.
    pub fn from_json(value: &serde_json::Value) -> Result<Self, String> {
        serde_json::from_value::<Self>(value.clone()).map_err(|e| e.to_string())?.validated()
    }

    fn validated(self) -> Result<Self, String> {
        self.validate()?;
        Ok(self)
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
        self.max_changed.as_ref().map_or(Ok(()), crate::tolerance::Tolerance::validate)?;
        self.pages.as_ref().map_or(Ok(()), crate::page_selection::PageSelection::validate)?;
        self.anti_aliasing.as_ref().map_or(Ok(()), crate::anti_aliasing::AntiAliasingRule::validate)?;
        if let Some(dpi) = self.pdf.as_ref().and_then(|p| p.dpi)
            && !(36..=600).contains(&dpi)
        {
            return Err("pdf.dpi must be 36 to 600".into());
        }
        if let Some(gallery) = &self.gallery {
            gallery.validate()?;
        }
        crate::derived::validate(&self.derived)?;
        if let Some(local) = &self.local {
            local.validate()?;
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
#[path = "config_tests.rs"]
mod tests;
