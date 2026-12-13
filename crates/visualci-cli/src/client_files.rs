//! Which files a run sends: the files under the paths given, and the snapshots a framework's snapshot files hold.

use super::*;

/// One snapshot split out of a snapshot file: its name, format, content and the file it came from.
pub struct FrameworkSnapshot {
    pub name: String,
    pub format: Format,
    pub content: Vec<u8>,
    pub file: PathBuf,
}

/// A prefix as the folder its snapshot names go in: `screenshots` names `home.png` `screenshots/home`. A prefix that
/// already ends in a separator (`/`, `-`, `_` or `.`) is kept as written (`v2-` names it `v2-home`), and one written
/// with Windows's separator (`app\\`) is a folder too.
#[must_use]
pub fn folder_prefix(prefix: &str) -> String {
    let prefix = prefix.replace('\\', "/");
    if prefix.is_empty() || prefix.ends_with(['/', '-', '_', '.']) { prefix } else { format!("{prefix}/") }
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Whether `path` is a symbolic link to a folder: never walked, so a link back to a parent (`out/self -> out`) can't
/// make a walk go round for ever.
fn links_to_folder(path: &Path) -> bool {
    is_link(path) && path.is_dir()
}

/// Whether `path` is a symbolic link to something outside `root`: a run never sends or copies it, so a link in a test
/// folder (`out/x.png -> ~/.ssh/id_ed25519`) can't carry a private file into an upload or the references.
fn links_outside(path: &Path, root: &Path) -> bool {
    if !is_link(path) {
        return false;
    }
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    path.canonicalize().map_or(true, |target| !target.starts_with(&root))
}

/// Snapshots from test frameworks' snapshot files under the given paths (`.snap`, `.ambr`), one per test, and the
/// other files it passed in `__snapshots__` folders (Vitest's `toMatchFileSnapshot` writes those): they're sent only
/// by an upload without `--from`, so the caller says so. With `framework`, every file is read as that framework's;
/// otherwise each file's own is detected.
pub fn collect_framework_snapshots(
    paths: &[PathBuf],
    framework: Option<Framework>,
    prefix: &str,
) -> Result<(Vec<FrameworkSnapshot>, Vec<PathBuf>)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<PathBuf>, skipped: &mut Vec<PathBuf>) -> Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if links_outside(&p, root) || links_to_folder(&p) {
                continue;
            }
            if p.is_dir() {
                if !matches!(name, "node_modules" | "target" | ".git") {
                    walk(&p, root, out, skipped)?;
                }
            } else if name.ends_with(".snap") || name.ends_with(".ambr") {
                out.push(p);
            } else if dir.file_name().is_some_and(|d| d == "__snapshots__") {
                skipped.push(p);
            }
        }
        Ok(())
    }
    let prefix = &folder_prefix(prefix);
    let (mut out, mut skipped) = (Vec::new(), Vec::new());
    for root in paths {
        let files = if root.is_dir() {
            let mut f = Vec::new();
            walk(root, root, &mut f, &mut skipped)?;
            f
        } else {
            vec![root.clone()]
        };
        for file in files {
            let content = std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
            let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let Some(fw) = framework.or_else(|| Framework::detect(file_name, &content)) else { continue };
            let entries = adapters::parse(fw, &content).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
            let relative = if root.is_dir() { file.strip_prefix(root).unwrap_or(&file) } else { Path::new(file_name) };
            let relative = relative.to_string_lossy();
            for e in entries {
                let name = format!("{prefix}{}", adapters::snapshot_name(&relative, &e.name));
                out.push(FrameworkSnapshot {
                    name,
                    format: e.format,
                    content: e.content.into_bytes(),
                    file: file.clone(),
                });
            }
        }
    }
    Ok((out, skipped))
}

/// Files to send, as (snapshot name, path), and files left out, as (path, why).
pub type Collected = (Vec<(String, PathBuf)>, Vec<(PathBuf, String)>);

/// Files under the given paths, with snapshot names from their paths (relative to a directory argument, without the
/// extension), and the files in directories that were left out, with why. PDFs, PNG, JPEG and WebP images are sent as
/// themselves; any other file that's text (Markdown, YAML, XML, CSV, SVG, source code...) as a text snapshot. Binary
/// files of other types and hidden files are skipped. A file named on the command line is always sent.
/// A relative path as a snapshot name: its parts joined with `/` on every OS, so a Windows runner names a file in a
/// folder as Linux and macOS do (`charts/bar`, not `charts\bar`), and their builds compare with the same baselines.
fn slash_path(path: &Path) -> String {
    path.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

pub fn collect(paths: &[PathBuf], prefix: &str, keep_extension: bool) -> Result<Collected> {
    fn walk(
        dir: &Path,
        root: &Path,
        out: &mut Vec<(String, PathBuf)>,
        skipped: &mut Vec<(PathBuf, String)>,
        prefix: &str,
        keep_extension: bool,
    ) -> Result<()> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)?.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            if links_outside(&p, root) {
                skipped.push((p, format!("a symbolic link to a file outside {}", root.display())));
            } else if links_to_folder(&p) {
                skipped.push((p, "a symbolic link to a folder".to_string()));
            } else if p.is_dir() {
                walk(&p, root, out, skipped, prefix, keep_extension)?;
            } else if let Some(reason) = skip_reason(&p) {
                skipped.push((p, reason));
            } else {
                let rel = p.strip_prefix(root).unwrap_or(&p);
                let rel = if keep_extension { rel.to_path_buf() } else { rel.with_extension("") };
                out.push((format!("{prefix}{}", slash_path(&rel)), p));
            }
        }
        Ok(())
    }
    let prefix = &folder_prefix(prefix);
    let (mut out, mut skipped) = (Vec::new(), Vec::new());
    for path in paths {
        if path.is_dir() {
            walk(path, path, &mut out, &mut skipped, prefix, keep_extension)?;
        } else {
            let name = if keep_extension { path.file_name() } else { path.file_stem() };
            let name = name.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            out.push((format!("{prefix}{name}"), path.clone()));
        }
    }
    Ok((out, skipped))
}

/// Refuse a set of snapshots where two files would be the same snapshot (the same name and platform), before anything
/// is uploaded: names drop the extension, so `welcome.html` and `welcome.txt` are both `welcome`.
///
/// # Errors
/// Names every clash, with both files.
pub fn check_unique(snapshots: &[Snapshot]) -> Result<()> {
    let mut seen: std::collections::HashMap<(&str, &str), &Path> = std::collections::HashMap::new();
    let mut clashes = Vec::new();
    for s in snapshots {
        if let Some(first) = seen.insert((s.name.as_str(), s.platform.as_str()), &s.path)
            && first != s.path
        {
            clashes.push(format!("  {}: {} and {}", s.name, first.display(), s.path.display()));
        }
    }
    if clashes.is_empty() {
        return Ok(());
    }
    bail!(
        "{} {} would be the same snapshot, so nothing was uploaded:\n{}\nNames drop the file's extension. Pass \
         --keep-extension (or `keep_extension: true` on the visualci.yml upload) to keep it in the name, or upload \
         them with different --prefix values. A backslash in a name counts as / (`a\\b` and `a/b` are one name).",
        clashes.len(),
        if clashes.len() == 1 { "pair of files" } else { "pairs of files" },
        clashes.join("\n")
    )
}

/// Why a file in a directory isn't sent, or `None` when it is.
fn skip_reason(p: &Path) -> Option<String> {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.starts_with('.') {
        return Some("hidden file".into());
    }
    let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    if matches!(ext.as_deref(), Some("pdf" | "png" | "jpg" | "jpeg" | "webp")) {
        return None;
    }
    if ext.as_deref().is_some_and(|e| visualci_core::office::FORMATS.iter().any(|(office, _)| *office == e)) {
        return None;
    }
    let mut head = vec![0u8; 8192];
    let n = std::fs::File::open(p).and_then(|mut f| std::io::Read::read(&mut f, &mut head)).ok()?;
    looks_binary(&head[..n])
        .then(|| "binary file: not a PDF, an Office document, a PNG, JPEG or WebP image, or text".to_string())
}

/// Whether the start of a file is binary: a NUL byte, or bytes that aren't UTF-8 (a character cut off at the end of
/// the sample doesn't count).
fn looks_binary(head: &[u8]) -> bool {
    head.contains(&0) || std::str::from_utf8(head).is_err_and(|e| e.error_len().is_some())
}

#[cfg(test)]
#[path = "client_files_tests.rs"]
mod tests;
