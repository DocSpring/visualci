//! `visualci upload --manifest`: a file listing snapshots, which client libraries and test helpers write.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::client::Snapshot;

#[derive(serde::Deserialize)]
struct ManifestEntry {
    name: String,
    /// The file. Left out with `error`.
    #[serde(default)]
    path: Option<PathBuf>,
    /// The test crashed before writing the file: the snapshot is sent as failed with this message.
    #[serde(default)]
    error: Option<String>,
    /// A failure's kind (`document`, `image` or `text`).
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    platform: String,
    threshold: Option<f64>,
    engine: Option<String>,
    /// Text: `text`, `json` or `html`.
    format: Option<String>,
    /// Text: `{"json_paths": [...], "text_patterns": [...]}` to ignore in this snapshot only.
    #[serde(default)]
    ignore: Option<serde_json::Value>,
    /// Anything the snapshot carries for VisualCI: `{"derived_rects": [[x, y, width, height], …]}`.
    #[serde(default)]
    meta: Option<serde_json::Value>,
}

/// The snapshots a manifest lists.
///
/// # Errors
/// When it can't be read or an entry is wrong.
pub fn read(path: &Path) -> Result<Vec<Snapshot>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    // A JSON array, or JSON Lines (one entry per line, which test helpers append to from parallel processes). A later
    // entry with the same name and platform replaces an earlier one.
    let entries: Vec<ManifestEntry> = if text.trim_start().starts_with('[') {
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
    } else {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .enumerate()
            .map(|(i, l)| serde_json::from_str(l).with_context(|| format!("{}:{}", path.display(), i + 1)))
            .collect::<Result<_>>()?
    };
    let mut index = std::collections::HashMap::new();
    let mut deduped: Vec<ManifestEntry> = Vec::new();
    for e in entries {
        let key = (e.name.clone(), e.platform.clone());
        match index.get(&key) {
            Some(&i) => deduped[i] = e,
            None => {
                index.insert(key, deduped.len());
                deduped.push(e);
            }
        }
    }
    deduped
        .into_iter()
        .enumerate()
        .map(|(i, e)| {
            let path = match (e.path, &e.error) {
                (Some(_), Some(_)) => bail!("{} entry {}: give either path or error, not both", path.display(), i + 1),
                (None, None) => {
                    bail!("{} entry {}: give the file's path, or error when it wasn't made", path.display(), i + 1)
                }
                (path, _) => path.unwrap_or_default(),
            };
            Ok(Snapshot {
                name: e.name,
                platform: e.platform,
                path,
                threshold: e.threshold,
                engine: e.engine,
                format: e.format,
                content: None,
                ignore: e.ignore,
                meta: e.meta,
                error: e.error,
                kind: e.kind,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    #[test]
    fn a_manifest_entry_with_an_error_and_no_path_is_a_failure() {
        let dir = std::env::temp_dir().join(format!("visualci-manifest-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = dir.join("manifest.jsonl");
        std::fs::write(
            &manifest,
            "{\"name\": \"invoices/acme\", \"path\": \"acme.pdf\"}\n{\"name\": \"invoices/globex\", \"error\": \"boom\", \"kind\": \"document\"}\n",
        )
        .unwrap();
        let snapshots = crate::manifest::read(&manifest).unwrap();
        assert_eq!(snapshots[0].error, None);
        assert_eq!(snapshots[0].path, PathBuf::from("acme.pdf"));
        assert_eq!((snapshots[1].error.as_deref(), snapshots[1].kind.as_deref()), (Some("boom"), Some("document")));

        std::fs::write(&manifest, "{\"name\": \"a\", \"path\": \"a.pdf\", \"error\": \"boom\"}\n").unwrap();
        assert!(format!("{:#}", crate::manifest::read(&manifest).unwrap_err()).contains("not both"));
        std::fs::write(&manifest, "{\"name\": \"a\"}\n").unwrap();
        assert!(format!("{:#}", crate::manifest::read(&manifest).unwrap_err()).contains("give the file's path"));
        // A derived snapshot's rectangles reach the registration as its `meta`
        std::fs::write(
            &manifest,
            "{\"name\": \"landing\", \"path\": \"a.pdf\", \"meta\": {\"derived_rects\": [[1, 2, 3, 4]]}}\n",
        )
        .unwrap();
        let meta = crate::manifest::read(&manifest).unwrap().remove(0).meta;
        assert_eq!(meta, Some(serde_json::json!({ "derived_rects": [[1, 2, 3, 4]] })));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
