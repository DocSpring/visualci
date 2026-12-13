//! Finding a run's snapshots from visualci.yml's `local.snapshots`: each new file with its reference, and the
//! references that were removed.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};
use visualci_core::local::pattern::{self, Pattern};
use visualci_core::local::{self, Compiled, Kind};

/// Where a reference's bytes come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The file in the working tree.
    Files,
    /// The file at this commit (a full hash).
    Git(String),
}

/// One snapshot found, before it's compared. Paths are relative to visualci.yml's folder, with `/`.
#[derive(Clone, Debug)]
pub struct Found {
    pub mapping: usize,
    pub kind: Kind,
    pub reference: String,
    /// The new file; none when the snapshot was removed.
    pub source: Option<String>,
    pub origin: Origin,
}

impl Found {
    /// Its name: the reference's path without the extension.
    pub fn name(&self) -> &str {
        visualci_core::local::manifest::name_of(&self.reference)
    }
}

/// The kind of file a path is, by its extension: a PDF, an image, or neither.
pub fn kind_of(path: &str) -> Option<Kind> {
    if path.to_ascii_lowercase().ends_with(".pdf") {
        Some(Kind::Pdf)
    } else if local::is_image(Path::new(path)) {
        Some(Kind::Image)
    } else {
        None
    }
}

/// Whether `path` is an Office document, saying so on stderr when it is: a local run leaves it out, since it's
/// converted to a PDF only on VisualCI, in the renderer's sandbox (sc-12360).
fn office_left_out(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let office = ext.is_some_and(|e| visualci_core::office::FORMATS.iter().any(|(o, _)| *o == e));
    if office {
        eprintln!("visualci: left out {path}: Office documents are compared on VisualCI only (`visualci upload`)");
    }
    office
}

/// Whether a file is a variant (`home.v2.png`), which is accepted, never a snapshot of its own.
fn is_variant(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    local::split_variant(stem).1.is_some()
}

/// Every plain file under `base/root`, relative to `base`, with `/`. Symbolic links, hidden files and folders,
/// `node_modules` and the folders in `skip` are left out.
fn walk(base: &Path, root: &str, skip: &[&Path]) -> Result<Vec<String>> {
    walk_pruned(base, root, skip, &["node_modules"])
}

/// [`walk`], leaving out every folder named in `prune` as well (`visualci init` skips build output and dependencies).
pub(crate) fn walk_pruned(base: &Path, root: &str, skip: &[&Path], prune: &[&str]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let start = if root.is_empty() { base.to_path_buf() } else { base.join(root) };
    if !std::fs::symlink_metadata(&start).is_ok_and(|m| m.is_dir()) {
        return Ok(out);
    }
    let mut stack = vec![start];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?;
        for entry in entries.filter_map(std::result::Result::ok) {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Ok(kind) = entry.file_type() else { continue };
            if name.starts_with('.') || kind.is_symlink() || skip.contains(&path.as_path()) {
                continue;
            }
            if kind.is_dir() {
                if !prune.contains(&&*name) {
                    stack.push(path);
                }
            } else if kind.is_file()
                && let Ok(rel) = path.strip_prefix(base)
            {
                out.push(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// A mapping of new files: each one matching `new`, with its reference from the template, and with `complete`, every
/// reference with no new file as removed (when the new files' folder exists, so the tests ran).
fn files(i: usize, base: &Path, skip: &[&Path], m: (&Pattern, &str, Option<&Pattern>)) -> Result<Vec<Found>> {
    let (new, template, complete) = m;
    let mut out = Vec::new();
    let mut references = BTreeSet::new();
    for path in walk(base, &new.root(), skip)? {
        if new.matches(&path).is_some() && office_left_out(&path) {
            continue;
        }
        let (Some(caps), Some(kind)) = (new.matches(&path), kind_of(&path)) else { continue };
        let reference = pattern::fill(template, &caps).map_err(anyhow::Error::msg)?;
        if reference == path {
            bail!("local.snapshots[{i}]: {path} is its own reference: point `reference` somewhere else");
        }
        if kind_of(&reference) != Some(kind) {
            bail!(
                "local.snapshots[{i}]: {path}'s reference is {reference}: compare images with images and PDFs with PDFs"
            );
        }
        references.insert(reference.clone());
        out.push(Found { mapping: i, kind, reference, source: Some(path), origin: Origin::Files });
    }
    let ran = base.join(new.root()).is_dir();
    if let Some(pattern) = complete.filter(|_| ran) {
        for path in walk(base, &pattern.root(), skip)? {
            if pattern.matches(&path).is_none() || references.contains(&path) || is_variant(&path) {
                continue;
            }
            if let Some(kind) = kind_of(&path) {
                out.push(Found { mapping: i, kind, reference: path, source: None, origin: Origin::Files });
            }
        }
    }
    Ok(out)
}

/// Runs git in `base`, with every pathspec taken literally (a file named `*.png` or `a[b].png` is that file), and
/// returns what it printed. Every git command verify and review run goes through here.
///
/// # Errors
/// When git can't start, or fails (its stderr).
pub(crate) fn git<S: AsRef<std::ffi::OsStr>>(base: &Path, args: &[S]) -> Result<Vec<u8>> {
    git_with(base, args, None)
}

/// [`git`] with `input` on its stdin.
///
/// # Errors
/// When git can't start, or fails (its stderr).
pub(crate) fn git_with<S: AsRef<std::ffi::OsStr>>(base: &Path, args: &[S], input: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut command = Command::new("git");
    command.arg("--literal-pathspecs").arg("-C").arg(base).args(args);
    command.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    command.stdin(if input.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() });
    let mut child = command.spawn().context("running git")?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        std::io::Write::write_all(&mut stdin, input).context("writing to git")?;
    }
    let output = child.wait_with_output().context("running git")?;
    if !output.status.success() {
        let shown: Vec<String> = args.iter().map(|a| a.as_ref().to_string_lossy().into_owned()).collect();
        bail!("git {} failed: {}", shown.join(" "), String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(output.stdout)
}

/// The commit `against` names, as a full hash.
///
/// # Errors
/// Not a git repository, or no such commit.
pub fn commit(base: &Path, against: &str) -> Result<String> {
    let spec = format!("{against}^{{commit}}");
    let out = git(base, &["rev-parse", "--verify", "--quiet", "--end-of-options", &spec])
        .with_context(|| format!("`against: git` compares with {against}, which this repository doesn't have"))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// A file's bytes at a commit, as checking it out would write them: through its filters, so a Git LFS file is its
/// image, not its pointer.
///
/// # Errors
/// git fails, or the file isn't there.
pub fn show(base: &Path, commit: &str, path: &str) -> Result<Vec<u8>> {
    git(base, &["cat-file", "--filters", &format!("{commit}:./{path}")])
}

/// A mapping compared with git: each file matching `references` that differs from the commit (changed), that the
/// commit doesn't have (added) or that's gone from the working tree (removed).
fn against_git(i: usize, base: &Path, references: &Pattern, commit: &str) -> Result<Vec<Found>> {
    let root = references.root();
    let scope = if root.is_empty() { ".".to_string() } else { root };
    // `scope` is a folder from visualci.yml, taken literally (`--literal-pathspecs`)
    let diff = git(base, &["diff", "--relative", "--name-status", "-z", "--no-renames", commit, "--", &scope])?;
    let untracked = git(base, &["ls-files", "--others", "--exclude-standard", "-z", "--", &scope])?;
    let mut changes: Vec<(char, String)> = Vec::new();
    let mut fields = diff.split(|b| *b == 0).filter(|f| !f.is_empty());
    while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
        changes.push((char::from(status[0]), String::from_utf8_lossy(path).into_owned()));
    }
    for path in untracked.split(|b| *b == 0).filter(|f| !f.is_empty()) {
        changes.push(('A', String::from_utf8_lossy(path).into_owned()));
    }
    let mut out = Vec::new();
    for (status, path) in changes {
        if references.matches(&path).is_some() && office_left_out(&path) {
            continue;
        }
        let Some(kind) = kind_of(&path) else { continue };
        if references.matches(&path).is_none() || is_variant(&path) {
            continue;
        }
        let source = (status != 'D').then(|| path.clone());
        out.push(Found { mapping: i, kind, reference: path, source, origin: Origin::Git(commit.to_string()) });
    }
    Ok(out)
}

/// Every snapshot the mappings find, by name, refusing two with one name.
///
/// # Errors
/// A folder that can't be read, git failing, or a mapping that gives a bad reference.
pub fn all(base: &Path, mappings: &[Compiled], against: &str, skip: &[&Path]) -> Result<(Vec<Found>, Option<String>)> {
    let mut out = Vec::new();
    let mut commit_hash = None;
    for (i, m) in mappings.iter().enumerate() {
        match m {
            Compiled::Files { new, reference, complete } => {
                out.extend(files(i, base, skip, (new, reference, complete.as_ref()))?);
            }
            Compiled::Git { references } => {
                let hash = match &commit_hash {
                    Some(h) => h,
                    None => commit_hash.insert(commit(base, against)?),
                };
                out.extend(against_git(i, base, references, hash)?);
            }
        }
    }
    out.sort_by(|a, b| a.name().cmp(b.name()));
    for pair in out.windows(2) {
        if pair[0].name() == pair[1].name() {
            let from = |f: &Found| f.source.clone().unwrap_or_else(|| f.reference.clone());
            bail!(
                "{} and {} are both the snapshot {}: change one of visualci.yml's local.snapshots",
                from(&pair[0]),
                from(&pair[1]),
                pair[0].name()
            );
        }
    }
    Ok((out, commit_hash))
}
