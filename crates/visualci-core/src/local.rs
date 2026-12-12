//! Local VisualCI (sc-12046): compares a test run's screenshots and PDFs with the references a repository already
//! keeps, wherever its test tools keep them, with no hosted service. visualci.yml's `local.snapshots` maps each new
//! file to its reference ([`Mapping`]); git is the store, and approving a change is writing the new file over its
//! reference and staging it.
//!
//! A page matches when the new image matches its reference or any variant beside it (`home.v2.png`) with the
//! snapshot's threshold, masks and tolerance, as the hosted service compares it ([`Rules`]). Variants are numbered from
//! 2; gaps don't matter.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::{Config, ImageMask};
use crate::diff::{DiffOptions, DiffResult, diff_files};
use crate::tolerance::MaxChanged;

#[path = "local_manifest.rs"]
pub mod manifest;
#[path = "local_pattern.rs"]
pub mod pattern;

pub use manifest::MANIFEST;
use pattern::Pattern;

/// Where `visualci verify` writes what it found, when visualci.yml doesn't say. It ignores itself in git.
pub const RESULTS: &str = ".visualci";

/// visualci.yml's `local:`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocalConfig {
    /// Where the tests write new files, and where each one's reference lives. `visualci init` proposes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub snapshots: Vec<Mapping>,
    /// Where `visualci verify` writes its manifest, diffs and copies, relative to this file. Default `.visualci`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<String>,
}

/// One mapping: either a pattern for new files and a template for their references (`new` and `reference`), or
/// references a test tool updates in place, compared with git (`references` and `against: git`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    /// The files a test run writes: `tmp/screenshots/{path}`, `**/{name}.received.{ext}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<String>,
    /// Each new file's reference: `spec/fixtures/screenshots/{path}`, `{dir}/{name}.verified.{ext}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// References a test tool rewrites when run with its update flag: `tests/**/*-snapshots/**/*.png`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub references: Option<String>,
    /// `git`: compare `references` in the working tree with the commit `visualci verify --against` names (HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub against: Option<String>,
    /// The tests write every new file on each run (two folders that mirror each other), so a reference with no new
    /// file was removed. Leave it out for tools that write a new file only when it differs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub complete: bool,
}

/// A mapping, compiled.
#[derive(Clone, Debug)]
pub enum Compiled {
    /// New files by pattern, each with its reference from the template; with `complete`, the template as a pattern,
    /// to find the references whose new file is gone.
    Files { new: Pattern, reference: String, complete: Option<Pattern> },
    /// References updated in place, compared with git.
    Git { references: Pattern },
}

impl Mapping {
    /// Checks and compiles it.
    ///
    /// # Errors
    /// A missing or extra key, or a pattern or template that doesn't parse or could leave the repository.
    pub fn compile(&self) -> Result<Compiled, String> {
        match (&self.new, &self.reference, &self.references, self.against.as_deref()) {
            (Some(new), Some(reference), None, None) => {
                let new = Pattern::parse(new)?;
                pattern::check_template(reference, &new)?;
                let complete = if self.complete {
                    if reference.contains("{dir}") {
                        return Err(format!("reference {reference:?}: `complete` needs a reference without {{dir}}"));
                    }
                    Some(Pattern::parse(reference)?)
                } else {
                    None
                };
                Ok(Compiled::Files { new, reference: reference.trim().to_string(), complete })
            }
            (None, None, Some(_), Some("git")) if self.complete => {
                Err("`complete` is for `new` and `reference`: git already knows what was removed".into())
            }
            (None, None, Some(references), Some("git")) => {
                let references = Pattern::parse(references)?;
                if !references.placeholders().is_empty() {
                    return Err(format!(
                        "references {:?}: use `*` and `**` here, not placeholders",
                        references.as_str()
                    ));
                }
                Ok(Compiled::Git { references })
            }
            (None, None, Some(_), other) => Err(format!(
                "`references` goes with `against: git`{}",
                other.map_or(String::new(), |o| format!(", not {o:?}"))
            )),
            _ => Err("each mapping has `new` and `reference`, or `references` and `against: git`".into()),
        }
    }
}

impl LocalConfig {
    /// The results folder: `local.results` under `base` (visualci.yml's folder), or `.visualci` there.
    #[must_use]
    pub fn results_dir(&self, base: &Path) -> PathBuf {
        base.join(self.results.as_deref().unwrap_or(RESULTS))
    }

    /// Checks every mapping and the results folder.
    ///
    /// # Errors
    /// Names the mapping and the problem.
    pub fn validate(&self) -> Result<(), String> {
        for (i, m) in self.snapshots.iter().enumerate() {
            m.compile().map_err(|e| format!("local.snapshots[{i}]: {e}"))?;
        }
        if let Some(results) = &self.results
            && (pattern::normalize(results).is_none() || results.split(['/', '\\']).any(|p| p == ".."))
        {
            return Err(format!(
                "local.results: {results:?} must be relative and stay inside the repository, with no `..`"
            ));
        }
        Ok(())
    }
}

/// A file name's stem without its variant: `payment.v2` is (`payment`, `Some(2)`), `payment` is (`payment`, `None`).
/// Variants are numbered from 2 (the reference itself is the first), so `.v1` and `.v0` aren't variants.
#[must_use]
pub fn split_variant(stem: &str) -> (&str, Option<u32>) {
    if let Some((base, n)) = stem.rsplit_once(".v")
        && !base.is_empty()
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
        && !n.starts_with('0')
        && let Ok(n) = n.parse::<u32>()
        && n >= 2
    {
        return (base, Some(n));
    }
    (stem, None)
}

/// The image files VisualCI compares, by extension, in lower case.
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp"];

/// Whether a file is an image VisualCI compares (PNG, JPEG, WebP), by its extension.
#[must_use]
pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGE_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Refuses a write or delete at `target` when it isn't under `root`, or when it, a folder between it and `root`, or
/// `root` itself is a symbolic link: a committed `page-1.png -> ~/.bashrc` would otherwise have approving overwrite the
/// file it points to. Paths that don't exist yet are fine.
///
/// # Errors
/// Names the link.
pub fn refuse_links(root: &Path, target: &Path) -> Result<(), String> {
    let inside = target.strip_prefix(root).ok();
    if inside.is_none_or(|rel| rel.components().any(|c| !matches!(c, std::path::Component::Normal(_)))) {
        return Err(format!("{} isn't in {}", target.display(), root.display()));
    }
    for path in target.ancestors() {
        if is_link(path) {
            return Err(format!(
                "{} is a symbolic link: VisualCI writes reference files only as plain files in plain folders",
                path.display()
            ));
        }
        if path == root {
            break;
        }
    }
    Ok(())
}

/// The variants beside a reference: `home.v2.png` and `home.v3.png` for `home.png`, by number. Symbolic links are left
/// out.
#[must_use]
pub fn variants(reference: &Path) -> Vec<(u32, PathBuf)> {
    let (Some(dir), Some(stem), Some(ext)) = (
        reference.parent(),
        reference.file_stem().and_then(|s| s.to_str()),
        reference.extension().and_then(|e| e.to_str()),
    ) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<(u32, PathBuf)> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| !is_link(p) && p.extension().and_then(|e| e.to_str()) == Some(ext))
        .filter_map(|p| {
            let (base, n) = split_variant(p.file_stem()?.to_str()?);
            (base == stem).then_some(n).flatten().map(|n| (n, p))
        })
        .collect();
    out.sort();
    out
}

/// Where a reference's variant `n` goes: `home.png`'s 2 is `home.v2.png`.
#[must_use]
pub fn variant_path(reference: &Path, n: u32) -> PathBuf {
    let stem = reference.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let ext = reference.extension().and_then(|e| e.to_str()).unwrap_or("png");
    reference.with_file_name(format!("{stem}.v{n}.{ext}"))
}

/// The number a new variant gets: one past the highest there is, and at least 2. None when the highest is already
/// the largest number there can be (a committed `home.v4294967295.png`).
#[must_use]
pub fn next_variant(variants: &[(u32, PathBuf)]) -> Option<u32> {
    variants.iter().map(|(n, _)| *n).max().map_or(Some(2), |n| n.checked_add(1))
}

/// How a snapshot's pages are compared, from `visualci.yml` (or its absence), as the hosted service picks them when
/// neither the snapshot nor the project sets them: the file's threshold, anti-aliasing, tolerance and masks for the
/// name, else the default for the kind (a screenshot 0.05 with anti-aliasing ignored; a PDF's pages exact).
#[derive(Clone, Copy, Debug, Default)]
pub struct Rules<'a> {
    pub config: Option<&'a Config>,
}

/// What a snapshot is: a screenshot or other image, or a PDF.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Pdf,
}

impl Rules<'_> {
    #[must_use]
    pub fn options(&self, name: &str, kind: Kind) -> DiffOptions {
        let default = if kind == Kind::Image { DiffOptions::SCREENSHOT } else { DiffOptions::EXACT };
        let threshold = self.config.and_then(|c| c.threshold_for(name)).unwrap_or(default.threshold);
        let ignore_anti_aliasing = self
            .config
            .and_then(|c| c.anti_aliasing.as_ref())
            .and_then(|r| r.for_snapshot(name))
            .map_or(default.ignore_anti_aliasing, crate::anti_aliasing::AntiAliasing::ignored);
        DiffOptions { threshold, ignore_anti_aliasing }
    }

    #[must_use]
    pub fn mask(&self, name: &str) -> ImageMask {
        self.config.and_then(|c| c.ignore.as_deref()).map(|r| crate::config::mask_for(r, name)).unwrap_or_default()
    }

    #[must_use]
    pub fn max_changed(&self, name: &str) -> Option<MaxChanged> {
        self.config.and_then(|c| c.max_changed.as_ref()).and_then(|t| t.for_snapshot(name))
    }

    /// A document's pages to compare, as hosted: the file's `pages` for its name; `None` compares every page.
    #[must_use]
    pub fn pages(&self, name: &str) -> Option<crate::page_selection::Pages> {
        let file = self.config.and_then(|c| c.pages.as_ref())?;
        file.for_snapshot(name).filter(|p| !p.is_all()).cloned()
    }

    /// A screenshot's tolerance: the file's, else the few pixels a screenshot gets when nothing sets one, as hosted.
    #[must_use]
    pub fn screenshot_max_changed(&self, name: &str) -> MaxChanged {
        self.max_changed(name).unwrap_or(crate::tolerance::SCREENSHOT_DEFAULT)
    }
}

/// A page's or snapshot's result, in the hosted service's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The same pixels as the reference.
    Unchanged,
    /// Differs from the reference only under the threshold.
    WithinThreshold,
    /// Differs only inside masked areas.
    Masked,
    /// Changed less than `max_changed` allows.
    WithinTolerance,
    /// Matches a variant, not the reference.
    Variant,
    Changed,
    /// No reference yet.
    Added,
    /// A reference with nothing from this run.
    Removed,
    /// Differs from the reference, on a page `pages` in visualci.yml leaves out (sc-12360).
    NotCompared,
}

impl State {
    /// Whether it needs no one's approval.
    #[must_use]
    pub fn passes(self) -> bool {
        !matches!(self, Self::Changed | Self::Added | Self::Removed)
    }
}

/// One page compared: its state, the variant it matched, and the diff against the reference when it changed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PageResult {
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffResult>,
}

/// The state a diff gives, as the hosted service's `state_of`: masked or within the threshold when nothing counted,
/// within tolerance when `max_changed` allows it (never for a change of size), else changed.
#[must_use]
pub fn state_of(diff: &DiffResult, max_changed: Option<MaxChanged>) -> State {
    if !diff.size_changed && diff.changed_pixels == 0 {
        return if diff.masked_pixels > 0 { State::Masked } else { State::WithinThreshold };
    }
    if !diff.size_changed && max_changed.is_some_and(|m| m.allows(diff.changed_pixels, diff.changed_fraction)) {
        return State::WithinTolerance;
    }
    State::Changed
}

/// One accepted image: the reference (`variant: None`) or a variant, read.
pub struct Accepted<'a> {
    pub variant: Option<u32>,
    pub bytes: &'a [u8],
}

/// Compares one new image with its accepted images: the first that it matches (the same bytes, or a diff that passes)
/// decides, the reference before variants. When none passes, it's `Changed`, with the diff against the first and its
/// overlay (the changes in red, as a PNG); with none at all, `Added`. A page that passes by a diff (within the
/// threshold, masked, within tolerance) carries the diff.
///
/// # Errors
/// An image that doesn't decode or is too large to compare.
pub fn compare_page(
    head: &[u8],
    accepted: &[Accepted],
    options: DiffOptions,
    mask: &ImageMask,
    max_changed: Option<MaxChanged>,
) -> Result<(PageResult, Option<Vec<u8>>), String> {
    let mut first_diff = None;
    for candidate in accepted {
        let variant = candidate.variant;
        let found = |state: State, diff: Option<DiffResult>| {
            let state = if variant.is_some() { State::Variant } else { state };
            Ok((PageResult { state, variant, diff }, None))
        };
        if candidate.bytes == head {
            return found(State::Unchanged, None);
        }
        let label = variant.map_or_else(|| "the reference".to_string(), |n| format!("variant {n}"));
        let (diff, overlay) =
            diff_files(candidate.bytes, head, options, mask).map_err(|e| format!("comparing with {label}: {e}"))?;
        let state = state_of(&diff, max_changed);
        if state.passes() {
            return found(state, Some(diff));
        }
        first_diff.get_or_insert((diff, overlay));
    }
    Ok(match first_diff {
        Some((diff, overlay)) => (PageResult { state: State::Changed, variant: None, diff: Some(diff) }, overlay),
        None => (PageResult { state: State::Added, variant: None, diff: None }, None),
    })
}

/// A snapshot's state from its pages': added or removed when every page is, changed when any page needs approval,
/// a variant when any page matched one, else the first page's (unchanged when all are).
#[must_use]
pub fn snapshot_state(pages: &[State]) -> State {
    if pages.is_empty() {
        return State::Unchanged;
    }
    for whole in [State::Added, State::Removed] {
        if pages.iter().all(|s| *s == whole) {
            return whole;
        }
    }
    if pages.iter().any(|s| !s.passes()) {
        return State::Changed;
    }
    if pages.contains(&State::Variant) {
        return State::Variant;
    }
    pages.iter().copied().find(|s| *s != State::Unchanged).unwrap_or(State::Unchanged)
}

#[cfg(test)]
#[path = "local_tests.rs"]
mod tests;
