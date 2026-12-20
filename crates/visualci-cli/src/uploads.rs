//! Which files a run sends (the paths given, else visualci.yml's uploads, each found file a snapshot), and which
//! build they go to.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use visualci_core::adapters::Framework;
use visualci_core::snapshot_text::Format;

use crate::build_ids;
use crate::builds::closing_on_error;
use crate::cli::SnapshotOptions;
use crate::client::{self, Client, Snapshot};
use crate::config_file;

/// The snapshots the `uploads` in visualci.yml list, with paths relative to the file.
pub(crate) fn configured_uploads(options: &SnapshotOptions) -> Result<Vec<Snapshot>> {
    let found = config_file::discover()?
        .context("pass files or directories to upload, or list them under `uploads` in visualci.yml")?;
    uploads_of(&found, options)
}

pub(crate) fn uploads_of(found: &config_file::Found, options: &SnapshotOptions) -> Result<Vec<Snapshot>> {
    if found.config.uploads.is_empty() {
        bail!("{} has no `uploads`; pass files or directories to upload", found.path.display());
    }
    let mut out = Vec::new();
    for upload in &found.config.uploads {
        let path = found.dir().join(&upload.path);
        let options = SnapshotOptions {
            prefix: format!(
                "{}{}",
                client::folder_prefix(&options.prefix),
                client::folder_prefix(upload.prefix.as_deref().unwrap_or(""))
            ),
            from: upload.from.clone().or_else(|| options.from.clone()),
            format: upload.format.clone().or_else(|| options.format.clone()),
            keep_extension: upload.keep_extension || options.keep_extension,
            ..options.clone()
        };
        out.extend(snapshots_for(&[path], &options).with_context(|| format!("uploads: {}", upload.path))?);
    }
    Ok(out)
}

/// Warn about ignore rules whose globs match none of the snapshots the file's `uploads` would send. Globs match the
/// names VisualCI shows, which leave out the uploaded directory itself (`uploads: [{path: api}]` sends
/// `invoices/show`, not `api/invoices/show`).
pub(crate) fn warn_unmatched_rules(found: &config_file::Found) {
    let Some(rules) = found.config.ignore.as_deref().filter(|r| !r.is_empty()) else { return };
    if found.config.uploads.is_empty() {
        eprintln!(
            "note: ignore globs match snapshot names as VisualCI shows them; add `uploads` to check them against \
             your files here"
        );
        return;
    }
    let options = SnapshotOptions {
        prefix: String::new(),
        keep_extension: false,
        platform: String::new(),
        threshold: None,
        engine: None,
        format: None,
        from: None,
    };
    let names: Vec<String> = match uploads_of(found, &options) {
        Ok(snapshots) => snapshots.into_iter().map(|s| s.name).collect(),
        Err(e) => {
            eprintln!("note: couldn't list the files under `uploads` to check the ignore globs: {e:#}");
            return;
        }
    };
    for rule in rules {
        if !names.iter().any(|n| rule.applies_to(n)) {
            let example = names.first().map(|n| format!(" (for example {n:?})")).unwrap_or_default();
            eprintln!(
                "warning: the ignore rule for {:?} matches none of the {} snapshots under `uploads`{example}. Globs \
                 match snapshot names as VisualCI shows them, without the uploaded directory itself.",
                rule.snapshots,
                names.len()
            );
        }
    }
}

/// The paths an upload was given, for an error message.
pub(crate) fn describe_paths(paths: &[PathBuf]) -> String {
    if paths.is_empty() {
        return "visualci.yml's uploads".to_string();
    }
    paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
}

pub(crate) fn build_id(arg: Option<String>) -> Result<String> {
    build_ids::checked(arg.or_else(|| std::env::var("VISUALCI_BUILD_ID").ok()))
}

/// A path to upload that doesn't exist. Its message says what to check, and names the folders beside it: the usual
/// cause is tests that write somewhere else (a new user's first build failed on `apps/site/test-results/visual` with
/// only "No such file or directory", 21 Dec 2026).
#[derive(Debug)]
pub(crate) struct MissingPath(String);

impl std::fmt::Display for MissingPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MissingPath {}

/// The most folders [`missing_path`] names.
const FOLDERS_NAMED: usize = 5;

/// The error for a path that doesn't exist, naming the folders in the nearest folder above it that does. When its
/// parent is missing too, it says so: the tests most likely never ran.
pub(crate) fn missing_path(path: &Path) -> MissingPath {
    let mut message =
        format!("No snapshots: {} doesn't exist. Check that the tests ran and that they write there.", path.display());
    // The nearest folder above the path that exists; `None` is the current folder
    let mut existing = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = existing
        && std::fs::symlink_metadata(parent).is_err()
    {
        message.push_str(&format!(
            " {} doesn't exist either, so the tests probably didn't run or failed first.",
            parent.display()
        ));
        while let Some(folder) = existing
            && std::fs::symlink_metadata(folder).is_err()
        {
            existing = folder.parent().filter(|p| !p.as_os_str().is_empty());
        }
    }
    let mut folders: Vec<String> = std::fs::read_dir(existing.unwrap_or(Path::new(".")))
        .into_iter()
        .flatten()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();
    folders.sort();
    if !folders.is_empty() {
        let more = folders.len().saturating_sub(FOLDERS_NAMED);
        folders.truncate(FOLDERS_NAMED);
        let mut list = folders.join(", ");
        if more > 0 {
            list.push_str(&format!(" and {more} more"));
        }
        match existing {
            Some(folder) => message.push_str(&format!(" {} has: {list}.", folder.display())),
            None => message.push_str(&format!(" This folder has: {list}.")),
        }
    }
    MissingPath(message)
}

/// The snapshots `visualci upload` sends: the paths given, else visualci.yml's uploads. A path that doesn't exist
/// closes the build as failed with [`missing_path`]'s message, so the build page says what to check too. Finding no
/// files leaves the build open, since another upload may still send some.
pub(crate) fn upload_snapshots(
    client: &Client,
    build: Option<&str>,
    paths: &[PathBuf],
    manifest: bool,
    options: &SnapshotOptions,
) -> Result<Vec<Snapshot>> {
    let found = if paths.is_empty() && !manifest { configured_uploads(options) } else { snapshots_for(paths, options) };
    if let Err(e) = &found
        && e.chain().any(|cause| cause.is::<MissingPath>())
        && let Ok(id) = build_id(build.map(str::to_owned))
    {
        let _ = closing_on_error(client, &id, || Err::<(), _>(anyhow::anyhow!("{e:#}")));
    }
    found
}

pub(crate) fn snapshots_for(paths: &[PathBuf], options: &SnapshotOptions) -> Result<Vec<Snapshot>> {
    if let Some(path) = paths.iter().find(|p| std::fs::symlink_metadata(p).is_err()) {
        return Err(missing_path(path).into());
    }
    if let Some(f) = &options.format
        && Format::parse(f).is_none()
    {
        bail!("--format must be text, json or html");
    }
    if let Some(from) = &options.from {
        let framework = match from.as_str() {
            "auto" => None,
            other => Some(
                Framework::parse(other)
                    .with_context(|| format!("--from must be auto or one of {}", Framework::NAMES.join(", ")))?,
            ),
        };
        let (found, skipped) = client::collect_framework_snapshots(paths, framework, &options.prefix)?;
        if let Some(first) = skipped.first() {
            eprintln!("visualci: warning: {}", skipped_warning(first, skipped.len()));
        }
        if found.is_empty() {
            bail!("no snapshot files (.snap, .ambr) found");
        }
        return Ok(found
            .into_iter()
            .map(|f| Snapshot {
                name: f.name,
                platform: options.platform.clone(),
                path: f.file,
                threshold: None,
                engine: None,
                format: Some(options.format.clone().unwrap_or_else(|| f.format.as_str().to_string())),
                content: Some(f.content),
                ignore: None,
                meta: None,
                error: None,
                kind: None,
            })
            .collect());
    }
    let (found, skipped) = client::collect(paths, &options.prefix, options.keep_extension)?;
    if !skipped.is_empty() {
        eprintln!("visualci: skipped {} files:", skipped.len());
        for (path, reason) in &skipped {
            eprintln!("  {}: {reason}", path.display());
        }
    }
    Ok(found
        .into_iter()
        .map(|(name, path)| Snapshot {
            name,
            platform: options.platform.clone(),
            path,
            threshold: options.threshold,
            engine: options.engine.clone(),
            format: options.format.clone(),
            content: None,
            ignore: None,
            meta: None,
            error: None,
            kind: None,
        })
        .collect())
}

/// The warning for files in `__snapshots__` folders that `--from` passed: it reads `.snap` and `.ambr` files only, and
/// Vitest's `toMatchFileSnapshot` writes plain files (`invoice.html`) there.
pub(crate) fn skipped_warning(first: &std::path::Path, count: usize) -> String {
    let others = match count {
        0 | 1 => String::new(),
        n => format!(" and {} more", n - 1),
    };
    format!(
        "--from reads .snap and .ambr files, so it skipped {}{others} in __snapshots__; upload those in a command without --from",
        first.display()
    )
}

#[cfg(test)]
#[path = "uploads_tests.rs"]
mod tests;
