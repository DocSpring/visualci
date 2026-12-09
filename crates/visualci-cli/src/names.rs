//! Snapshot names as the CLI sends them.

use crate::client::Snapshot;

/// Write each name's backslashes as `/` ([`visualci_core::snapshot_name::normalize`]), as the server stores them: a
/// path built on Windows or by a shell that kept a backslash, and a test title with one. Before the groups and manifest
/// are hashed, so they match the server's.
pub fn normalize_names(snapshots: &mut [Snapshot]) {
    for s in snapshots {
        if let std::borrow::Cow::Owned(name) = visualci_core::snapshot_name::normalize(&s.name) {
            s.name = name;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A directory named with a backslash (a macOS workflow's `${rel/…/\/}` under bash 3.2) gives names written with
    /// `/`, as the server stores them, so the manifest and groups hashed from them match.
    #[test]
    fn names_with_backslashes_are_sent_with_slashes() {
        let snapshot = |name: &str| Snapshot {
            name: name.to_string(),
            platform: String::new(),
            path: PathBuf::from("x.png"),
            threshold: None,
            engine: None,
            format: None,
            content: None,
            ignore: None,
            meta: None,
            error: None,
            kind: None,
        };
        let mut snapshots = vec![snapshot(r"crates/egui_demo_app\/clock"), snapshot("screens/login")];
        normalize_names(&mut snapshots);
        let names: Vec<&str> = snapshots.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["crates/egui_demo_app/clock", "screens/login"]);
    }
}
