//! What `visualci init` looks at: every image and PDF in the repository, and whether git tracks it (a reference) or
//! not (a file a test run wrote), and the files that name test tools (package.json, playwright.config.ts, Cargo.toml,
//! composer.json, Gemfile).

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use visualci_core::local::{Compiled, Mapping, pattern::Pattern};

use crate::offline::verify::find::{git, kind_of, walk_pruned};

/// Folders that hold dependencies and build output, never a test's screenshots or their references.
pub const PRUNE: &[&str] = &[
    "node_modules",
    "bower_components",
    "vendor",
    "target",
    "dist",
    "build",
    "storybook-static",
    "coverage",
    "venv",
    "__pycache__",
    "Pods",
];

/// Folders a tool writes its own output to (diffs, reports, failed attempts), never a snapshot.
const TOOL_OUTPUT: &[&str] = &["__diff_output__", "__received_output__", "test-results", "playwright-report", "videos"];

/// The files detectors read, by name.
const TOOL_FILES: &[&str] = &["package.json", "Cargo.toml", "composer.json", "Gemfile"];

/// The repository as `visualci init` sees it.
pub struct Repo {
    pub base: PathBuf,
    /// Images and PDFs, relative to `base` with `/`, with whether git tracks each.
    pub files: Vec<(String, bool)>,
    /// The files that name test tools: [`TOOL_FILES`] and `playwright.config.*`.
    pub tool_files: Vec<String>,
    /// Files a proposal already covers, which later detectors leave alone.
    pub claimed: BTreeSet<String>,
    /// The top folders proposals read from: other files there are left out of the folders with no references.
    pub used: BTreeSet<String>,
}

impl Repo {
    /// Reads the repository at `base`, which git must track.
    ///
    /// # Errors
    /// Not a git repository, or a folder that can't be read.
    pub fn scan(base: &Path) -> Result<Self> {
        let Ok(listed) = git(base, &["ls-files", "-z", "--", "."]) else {
            bail!("{} isn't in a git repository: Local VisualCI keeps references in git", base.display());
        };
        // ls-files names paths from `base`, as the walk does.
        let tracked: HashSet<String> =
            listed.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into()).collect();
        let mut files = Vec::new();
        let mut tool_files = Vec::new();
        for path in walk_pruned(base, "", &[], PRUNE)? {
            let name = path.rsplit('/').next().unwrap_or(&path);
            if TOOL_FILES.contains(&name) || name.starts_with("playwright.config.") {
                tool_files.push(path);
            } else if kind_of(&path).is_some() && !path.split('/').any(|p| TOOL_OUTPUT.contains(&p)) {
                let is_tracked = tracked.contains(&path);
                files.push((path, is_tracked));
            }
        }
        Ok(Self { base: base.to_path_buf(), files, tool_files, claimed: BTreeSet::new(), used: BTreeSet::new() })
    }

    /// The tool files with this name (`package.json`) or prefix (`playwright.config.`), with their text.
    pub fn tool_files(&self, name: &str) -> Vec<(String, String)> {
        self.tool_files
            .iter()
            .filter(|p| {
                let file = p.rsplit('/').next().unwrap_or(p);
                file == name || (name.ends_with('.') && file.starts_with(name))
            })
            .filter_map(|p| Some((p.clone(), std::fs::read_to_string(self.base.join(p)).ok()?)))
            .collect()
    }

    /// The folders (relative, `""` for the top) holding a tool file of this name that mentions `needle`.
    pub fn depends_on(&self, name: &str, needle: &str) -> Vec<String> {
        self.tool_files(name).into_iter().filter(|(_, text)| text.contains(needle)).map(|(p, _)| dir_of(&p)).collect()
    }

    /// The images and PDFs no proposal covers yet, tracked or not.
    pub fn unclaimed(&self, tracked: bool) -> impl Iterator<Item = &str> {
        self.files.iter().filter(move |(p, t)| *t == tracked && !self.claimed.contains(p)).map(|(p, _)| p.as_str())
    }

    /// How many tracked files (references) and untracked ones (new files) the mapping covers, marking them claimed,
    /// with the files `output`'s patterns match.
    pub fn claim(&mut self, mapping: &Mapping, output: &[String]) -> (usize, usize) {
        let Ok(compiled) = mapping.compile() else { return (0, 0) };
        let output: Vec<Pattern> = output.iter().filter_map(|p| Pattern::parse(p).ok()).collect();
        self.claimed.extend(
            self.files.iter().filter(|(p, _)| output.iter().any(|o| o.matches(p).is_some())).map(|(p, _)| p.clone()),
        );
        let patterns: Vec<Pattern> = match &compiled {
            Compiled::Git { references } => vec![references.clone()],
            Compiled::Files { new, reference, complete } => {
                // A reference template beside its new file (`{dir}/...`) covers the same files anywhere.
                let anywhere = Pattern::parse(&reference.replace("{dir}", "**").replace("/../", "/")).ok();
                [Some(new.clone()), complete.clone(), anywhere].into_iter().flatten().collect()
            }
        };
        self.used.extend(patterns.iter().filter_map(|p| p.root().split('/').next().map(String::from)));
        let (mut references, mut new) = (0, 0);
        for (path, tracked) in &self.files {
            if patterns.iter().any(|p| p.matches(path).is_some()) {
                self.claimed.insert(path.clone());
                if *tracked { references += 1 } else { new += 1 }
            }
        }
        // Against git, verify reads only what git doesn't ignore: an ignored file there is the tool's, not a snapshot.
        if matches!(compiled, Compiled::Git { .. }) { (references, 0) } else { (references, new) }
    }
}

/// A file's folder, `""` at the top.
pub fn dir_of(path: &str) -> String {
    path.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_string())
}

/// Folders and a pattern joined with `/`, leaving out empty parts and `./`.
pub fn join(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|p| p.trim_start_matches("./").trim_matches('/'))
        .filter(|p| !p.is_empty() && *p != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// The deepest folder every path is in (`""` when they share none, or there are none).
pub fn common_dir<'a>(dirs: impl IntoIterator<Item = &'a str>) -> String {
    let mut common: Option<Vec<&str>> = None;
    for dir in dirs {
        let parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
        common = Some(match common {
            None => parts,
            Some(c) => c.iter().zip(&parts).take_while(|(a, b)| a == b).map(|(a, _)| *a).collect(),
        });
    }
    common.unwrap_or_default().join("/")
}
