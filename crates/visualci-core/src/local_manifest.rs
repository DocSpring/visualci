//! `manifest.json`, which `visualci verify` writes in the results folder (sc-12046). `review`, `report`, `fetch`, the
//! Action's local mode and the PR comment read it. Every path in it is relative: a snapshot's `reference` and `source`
//! to visualci.yml's folder, and every `*_file` to the results folder. So a results folder downloaded from CI works on
//! any machine as it is.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::pattern::{self, normalize};
use super::{Compiled, Kind, State};
use crate::diff::DiffResult;

/// The manifest's file name in the results folder.
pub const MANIFEST: &str = "manifest.json";
/// The version this code writes; a reader refuses another.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u32,
    /// Whether every snapshot passed: nothing changed, added or removed.
    pub passed: bool,
    /// What drew PDF pages (`mutool 1.26.3 140dpi`), when this run drew any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renderer: Option<String>,
    /// The git commit the references were read from, for a mapping that compares with git.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub against: Option<String>,
    pub snapshots: Vec<Snapshot>,
}

/// Whether a results folder's entry is one verify writes beside the results (its `.gitignore`), or an earlier CLI's
/// write lock: neither makes a folder someone else's.
#[must_use]
pub fn is_bookkeeping(name: &std::ffi::OsStr) -> bool {
    name == ".gitignore" || name == ".lock"
}

/// One snapshot: an image (one page) or a PDF (its pages).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    /// Its reference's path without the extension, as `/`-separated folders.
    pub name: String,
    pub kind: Kind,
    pub state: State,
    /// Which of visualci.yml's `local.snapshots` mappings found it, from 0.
    pub mapping: usize,
    /// Where its reference is (or will be, when it's new), relative to visualci.yml's folder.
    pub reference: String,
    /// The file the tests wrote, relative to visualci.yml's folder; none when it was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The SHA-256 of the new file's bytes as the comparison read them: approving writes a reference only when the
    /// file still has these bytes, so what's approved is what was compared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
    /// A document's new file as the tests wrote it, copied into the results folder (`files/<n>/new.pdf`) when it
    /// needs approval, so a results folder fetched from CI can be approved where the file was never written. An image
    /// has none: its page's new copy is the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    pub pages: Vec<Page>,
}

/// One page compared. An image's only page is page 1.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub page: u32,
    pub state: State,
    /// The variant it matched (`name.v2.png` is 2), when it matched one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<u32>,
    /// The copies in the results folder: the reference's image, the new image, and the diff overlay. A page that
    /// passed has none unless verify was asked to keep every file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_file: Option<String>,
    /// The comparison with the reference, when it ran one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<DiffResult>,
}

impl Manifest {
    /// Reads `manifest.json` from a results folder and checks every path in it ([`Manifest::check`]): a manifest
    /// fetched from CI was written by whoever ran that job.
    ///
    /// # Errors
    /// No manifest, one that doesn't parse, another version, or a path it mustn't name.
    pub fn read(results: &Path, mappings: &[Compiled]) -> Result<Self, String> {
        let file = results.join(MANIFEST);
        let bytes = std::fs::read(&file).map_err(|e| format!("reading {}: {e}", file.display()))?;
        let manifest: Self = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        if manifest.version != VERSION {
            return Err(format!(
                "{} is version {}, and this visualci reads version {VERSION}: run `visualci verify` again",
                file.display(),
                manifest.version
            ));
        }
        manifest.check(mappings).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(manifest)
    }

    /// Checks that each snapshot is one visualci.yml's mappings give: its `reference` and `source` are plain relative
    /// paths, the mapping it names gives that reference for that source, its name is the reference's, and each copy
    /// in the results folder has exactly the name `visualci verify` gives it. So no path in a manifest from elsewhere
    /// can reach a file the mappings don't.
    ///
    /// # Errors
    /// Names the snapshot and what's wrong.
    pub fn check(&self, mappings: &[Compiled]) -> Result<(), String> {
        for (i, s) in self.snapshots.iter().enumerate() {
            s.check(mappings).map_err(|e| format!("snapshot {} ({:?}): {e}", i + 1, s.name))?;
        }
        Ok(())
    }

    /// Moves every copy under `shards/<shard>/`, for `visualci fetch` merging shards whose verify each numbered its
    /// copies from 1.
    ///
    /// # Errors
    /// A shard name other than letters, digits, `-` and `_`.
    pub fn prefix(&mut self, shard: &str) -> Result<(), String> {
        if !shard_name(shard) {
            return Err(format!("shard {shard:?}: use letters, digits, `-` and `_`"));
        }
        for s in &mut self.snapshots {
            let pages = s.pages.iter_mut().flat_map(|p| [&mut p.new_file, &mut p.reference_file, &mut p.diff_file]);
            for file in pages.chain([&mut s.result]).flatten() {
                *file = format!("shards/{shard}/{file}");
            }
        }
        Ok(())
    }

    /// The snapshots that need someone's approval.
    pub fn waiting(&self) -> impl Iterator<Item = &Snapshot> {
        self.snapshots.iter().filter(|s| !s.state.passes())
    }
}

/// A plain relative path: no `..`, `.`, empty or absolute parts, backslashes or control characters.
fn plain(path: &str) -> bool {
    !path.chars().any(char::is_control) && normalize(path).as_deref() == Some(path)
}

/// The name `visualci verify` gives a reference: its path without the extension.
#[must_use]
pub fn name_of(reference: &str) -> &str {
    reference
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.ends_with('/') && !stem.is_empty())
        .map_or(reference, |(s, _)| s)
}

/// A shard's name in `shards/<name>/`: letters, digits, `-` and `_`.
fn shard_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A copy in the results folder must be `[shards/<name>/]files/<digits>/<name>`, with a name `name_ok` accepts: what
/// verify writes, or fetch after merging shards. Nothing else, so it can't name a file outside the folder.
fn in_files(file: &str, name_ok: impl Fn(&str) -> bool) -> bool {
    let parts: Vec<&str> = file.split('/').collect();
    let rest = match parts.as_slice() {
        ["shards", shard, "files", folder, name] if shard_name(shard) => Some((*folder, *name)),
        ["files", folder, name] => Some((*folder, *name)),
        _ => None,
    };
    plain(file)
        && rest.is_some_and(|(folder, name)| {
            !folder.is_empty() && folder.bytes().all(|b| b.is_ascii_digit()) && name_ok(name)
        })
}

/// A page's copy: `<page>-<side>.<ext>` in its snapshot's folder.
fn copy_ok(file: Option<&String>, page: u32, side: &str, png_only: bool) -> Result<(), String> {
    let Some(file) = file else { return Ok(()) };
    if !plain(file) {
        return Err(format!("page {page}'s {side} copy {file:?} isn't a plain relative path"));
    }
    let ok = in_files(file, |name| {
        name.strip_prefix(&format!("{page}-{side}."))
            .is_some_and(|ext| if png_only { ext == "png" } else { super::IMAGE_EXTENSIONS.contains(&ext) })
    });
    if ok { Ok(()) } else { Err(format!("page {page}'s {side} copy {file:?} isn't one verify writes")) }
}

impl Snapshot {
    fn check(&self, mappings: &[Compiled]) -> Result<(), String> {
        if !plain(&self.reference) {
            return Err(format!("reference {:?} isn't a plain relative path", self.reference));
        }
        if self.name != name_of(&self.reference) {
            return Err(format!("its name isn't its reference's, {:?}", name_of(&self.reference)));
        }
        if let Some(source) = &self.source
            && !plain(source)
        {
            return Err(format!("source {source:?} isn't a plain relative path"));
        }
        let fits = match (mappings.get(self.mapping), &self.source) {
            (None, _) => return Err(format!("visualci.yml has no mapping {}", self.mapping)),
            (Some(Compiled::Git { references }), source) => {
                references.matches(&self.reference).is_some() && source.as_ref().is_none_or(|s| *s == self.reference)
            }
            (Some(Compiled::Files { new, reference, .. }), Some(source)) => new
                .matches(source)
                .and_then(|caps| pattern::fill(reference, &caps).ok())
                .is_some_and(|r| r == self.reference),
            (Some(Compiled::Files { complete, .. }), None) => {
                complete.as_ref().is_some_and(|p| p.matches(&self.reference).is_some())
            }
        };
        if !fits {
            return Err(format!(
                "visualci.yml's mapping {} doesn't give the reference {:?}",
                self.mapping, self.reference
            ));
        }
        if let Some(result) = &self.result
            && (self.kind != Kind::Pdf || !in_files(result, |name| name == "new.pdf"))
        {
            return Err(format!("the new file's copy {result:?} isn't one verify writes"));
        }
        if self.kind == Kind::Image && (self.pages.len() > 1 || self.pages.iter().any(|p| p.page != 1)) {
            return Err("an image has one page, page 1".into());
        }
        for p in &self.pages {
            copy_ok(p.new_file.as_ref(), p.page, "new", false)?;
            copy_ok(p.reference_file.as_ref(), p.page, "reference", false)?;
            copy_ok(p.diff_file.as_ref(), p.page, "diff", true)?;
        }
        Ok(())
    }
}

/// A copy's path in the results folder, for a manifest that passed [`Manifest::check`].
#[must_use]
pub fn copy_path(results: &Path, file: &str) -> PathBuf {
    file.split('/').fold(results.to_path_buf(), |p, part| p.join(part))
}

#[cfg(test)]
#[path = "local_manifest_tests.rs"]
mod tests;
