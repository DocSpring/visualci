//! Several results folders (one per shard or job) made into one, as `visualci verify` would have written it for all
//! their snapshots: one manifest, the snapshots numbered again from 1, and each one's copies moved to its new
//! `files/<NNNN>/`. Every manifest is read with [`Manifest::read`], which refuses any path visualci.yml's mappings
//! don't give, and the merged one is read again the same way.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use visualci_core::local::Compiled;
use visualci_core::local::manifest::{MANIFEST, Manifest, VERSION, copy_path};

/// A copy's folder for the `n`th snapshot, from 1.
fn files_of(n: usize) -> String {
    format!("files/{n:04}")
}

/// Merges the results folders `shards` (each with its label) into `into`, which must be empty.
///
/// # Errors
/// A manifest [`Manifest::read`] refuses, a snapshot two shards have, or the file system.
pub fn merge(shards: &[(String, PathBuf)], mappings: &[Compiled], into: &Path) -> Result<Manifest> {
    let mut merged = Manifest { version: VERSION, passed: true, renderer: None, against: None, snapshots: Vec::new() };
    let mut names = BTreeSet::new();
    for (label, folder) in shards {
        let m = Manifest::read(folder, mappings).map_err(|e| anyhow!("{label}: {e}"))?;
        merged.passed &= m.passed;
        for (field, theirs) in [(&mut merged.renderer, m.renderer), (&mut merged.against, m.against)] {
            match (field.as_ref(), theirs) {
                (Some(a), Some(b)) if *a != b => {
                    eprintln!("visualci fetch: the run's results folders differ: {a} and {b} ({label})");
                }
                (None, Some(b)) => *field = Some(b),
                _ => {}
            }
        }
        for (i, mut s) in m.snapshots.into_iter().enumerate() {
            // Letter case aside: on macOS and Windows refs/A.png and refs/a.png are one file
            if !names.insert(s.name.to_lowercase()) {
                bail!(
                    "the snapshot {:?} is in more than one of the run's results folders ({label} too): if they're \
                     separate suites, fetch one with `--suite <name>`",
                    s.name
                );
            }
            let (old, new) = (files_of(i + 1), files_of(merged.snapshots.len() + 1));
            // Only the copies the manifest names move, one by one: anything else an artifact put beside them
            // (security review F12) stays in the staging folder and is deleted with it.
            let pages = s.pages.iter_mut().flat_map(|p| [&mut p.new_file, &mut p.reference_file, &mut p.diff_file]);
            {
                for file in pages.chain([&mut s.result]).flatten() {
                    let Some(rest) = file.strip_prefix(&format!("{old}/")) else {
                        bail!("{label}'s manifest names {file}, which isn't in snapshot {}'s folder {old}", i + 1);
                    };
                    if rest.contains('/') || rest.contains('\\') {
                        bail!("{label}'s manifest names {file}, which isn't a copy verify writes");
                    }
                    let from = copy_path(folder, file);
                    if !std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
                        bail!("{label}'s manifest names {file}, which it doesn't hold");
                    }
                    let moved = format!("{new}/{rest}");
                    let to = copy_path(into, &moved);
                    std::fs::create_dir_all(to.parent().context("a copy's folder")?)?;
                    std::fs::rename(&from, &to).with_context(|| format!("moving {label}'s {file}"))?;
                    *file = moved;
                }
            }
            merged.snapshots.push(s);
        }
    }
    std::fs::write(into.join(MANIFEST), serde_json::to_vec_pretty(&merged)?)?;
    Manifest::read(into, mappings).map_err(|e| anyhow!("the merged results: {e}"))
}
