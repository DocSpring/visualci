//! Downloaded results are untrusted: a CI run's artifacts are written by whatever ran in that run, a pull request
//! from a fork included. Everything here writes only plain files and folders, under a folder it created itself, with
//! names that can't leave it, and stops at size limits it counts itself rather than trusting the archive's headers.

use std::io::{Read, Seek};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};

/// How much one fetch may write.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The most one downloaded file (a zip, or one CircleCI artifact) may be.
    pub download: u64,
    /// The most one file in the results may be.
    pub file: u64,
    /// The most all the files together may be.
    pub total: u64,
    /// The most files there may be.
    pub files: usize,
}

impl Limits {
    pub const DEFAULT: Self = Self { download: 2 << 30, file: 512 << 20, total: 4 << 30, files: 100_000 };
}

/// What has been written so far, against the limits.
#[derive(Debug)]
pub struct Budget {
    limits: Limits,
    bytes: u64,
    files: usize,
}

impl Budget {
    pub fn new(limits: Limits) -> Self {
        Self { limits, bytes: 0, files: 0 }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Writes `reader` to a new file `name` under `root`, counting what it writes against the limits. `name` is
    /// checked with [`relative`]; the file must not exist yet (the same name twice is an error), and its folders are
    /// made as plain folders.
    pub fn write(&mut self, root: &Path, name: &str, reader: &mut dyn Read) -> Result<PathBuf> {
        let rel = relative(name)?;
        self.files += 1;
        if self.files > self.limits.files {
            bail!("the results have more than {} files", self.limits.files);
        }
        let path = root.join(&rel);
        if let Some(parent) = path.parent() {
            make_dirs(root, parent)?;
        }
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).with_context(|| {
            format!("writing {name}: the results name it twice, or it clashes with another file's name")
        })?;
        let room = self.limits.file.min(self.limits.total - self.bytes);
        let written =
            std::io::copy(&mut reader.take(room + 1), &mut file).with_context(|| format!("writing {name}"))?;
        if written > room {
            if room < self.limits.file {
                bail!("the results are larger than {} bytes in all", self.limits.total);
            }
            bail!("{name} is larger than {} bytes", self.limits.file);
        }
        self.bytes += written;
        Ok(path)
    }
}

/// `name`, a slash-separated path from an archive or a CI provider, as a relative path that stays inside the folder
/// it's written to: no absolute paths, drive letters, `..`, `.`, empty parts, backslashes or control characters.
///
/// # Errors
/// Names the path it refused.
pub fn relative(name: &str) -> Result<PathBuf> {
    let refuse =
        || anyhow::anyhow!("refusing the path {name:?} from the CI run: it would be written outside the results");
    if name.is_empty() || name.contains('\\') || name.chars().any(char::is_control) || name.contains(':') {
        return Err(refuse());
    }
    let mut out = PathBuf::new();
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(refuse());
        }
        out.push(part);
    }
    if out.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(refuse());
    }
    Ok(out)
}

/// Makes `dir` and the folders between it and `root` as plain folders, refusing any that is something else (only
/// ever a file of the same name, since nothing here makes links).
fn make_dirs(root: &Path, dir: &Path) -> Result<()> {
    let rel = dir.strip_prefix(root).context("a folder outside the results")?;
    let mut path = root.to_path_buf();
    for part in rel.components() {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => bail!("{} is a file and a folder in the results", path.display()),
            Err(_) => std::fs::create_dir(&path).with_context(|| format!("making {}", path.display()))?,
        }
    }
    Ok(())
}

/// Writes the files of the zip `reader` under `root`. Refuses the whole archive at the first symbolic link, special
/// file, encrypted entry or path that would leave `root`. Folders are made as their files need them.
///
/// # Errors
/// What it refused, a limit, or a zip that doesn't read.
pub fn extract_zip(reader: impl Read + Seek, root: &Path, budget: &mut Budget) -> Result<usize> {
    let mut zip = zip::ZipArchive::new(reader).context("the artifact isn't a zip file")?;
    if zip.len() > budget.limits().files {
        bail!("the artifact has more than {} files", budget.limits().files);
    }
    let mut count = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).context("reading the artifact")?;
        let name = entry.name().context("an entry's name isn't valid")?.into_owned();
        if entry.is_symlink() {
            bail!("refusing {name:?} in the artifact: it's a symbolic link");
        }
        if entry.encrypted() {
            bail!("refusing {name:?} in the artifact: it's encrypted");
        }
        // The file type in the Unix mode, when there is one: only plain files and folders.
        if let Some(kind) = entry.unix_mode().map(|m| m & 0o170_000)
            && kind != 0
            && kind != 0o100_000
            && kind != 0o040_000
        {
            bail!("refusing {name:?} in the artifact: it isn't a plain file or folder");
        }
        if entry.is_dir() {
            let rel = relative(name.trim_end_matches('/'))?;
            make_dirs(root, &root.join(rel))?;
            continue;
        }
        budget.write(root, &name, &mut entry)?;
        count += 1;
    }
    Ok(count)
}
