//! Manifest and group hashes for large suites (sc-8868): a hash over every snapshot of a run, and one per group of
//! names, so a client can ask "is this group the same as its baseline?" without sending the group's files.
//!
//! The CLI computes them from what it would register, and the server computes the baseline's side from its own stored
//! snapshot rows (never from anything a client claims), with the same functions here, so the two agree exactly.
//!
//! An entry is everything that decides whether a snapshot compares as unchanged: its name and platform, its kind, its
//! fingerprint (the PDF's, the decoded pixels', or the text's SHA-256: what the server compares, not the file's bytes)
//! and the settings that change a comparison (threshold, anti-aliasing, render engine, text format, ignore rules).

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

/// The hashes' version: part of every hash, so a change to what's hashed never matches an old hash.
pub const VERSION: &str = "vci-manifest-1";

/// One snapshot, as hashed. Settings are as the server stores them: `format` only for text, `ignore` as the JSON of
/// the snapshot's own ignore rules (`{"json_paths":[],"text_patterns":[]}` when it has none).
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub platform: String,
    pub kind: String,
    pub fingerprint: String,
    pub format: Option<String>,
    pub engine: Option<String>,
    pub threshold: Option<f64>,
    pub ignore_anti_aliasing: Option<bool>,
    pub ignore: serde_json::Value,
}

impl Entry {
    /// The entry's line in a hash: a JSON array, so no field can run into the next.
    fn line(&self) -> String {
        serde_json::json!([
            self.name,
            self.platform,
            self.kind,
            self.fingerprint,
            self.format,
            self.engine,
            self.threshold,
            self.ignore_anti_aliasing,
            self.ignore,
        ])
        .to_string()
    }
}

/// How names are grouped: by default a name's group is the name without its last two segments
/// (`pdf_engine/forms/w9/page-1` → `pdf_engine/forms`); `Depth(n)` keeps the first `n` segments instead. A name with
/// too few segments is in the root group, `""`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grouping {
    #[default]
    AllButLastTwo,
    Depth(usize),
}

impl Grouping {
    /// The group a snapshot name is in.
    #[must_use]
    pub fn key(self, name: &str) -> String {
        let segments: Vec<&str> = name.split('/').collect();
        let keep = match self {
            Self::AllButLastTwo => segments.len().saturating_sub(2),
            // A group never takes the whole name: the last segment is always the snapshot's own.
            Self::Depth(n) => n.min(segments.len().saturating_sub(1)),
        };
        segments[..keep].join("/")
    }
}

fn hash_of<'a>(entries: impl Iterator<Item = &'a Entry>) -> String {
    let mut lines: Vec<String> = entries.map(Entry::line).collect();
    lines.sort_unstable();
    let mut h = Sha256::new();
    h.update(VERSION.as_bytes());
    for line in lines {
        h.update(b"\n");
        h.update(line.as_bytes());
    }
    hex::encode(h.finalize())
}

/// The hash of a whole run: every entry, in any order.
#[must_use]
pub fn manifest_hash(entries: &[Entry]) -> String {
    hash_of(entries.iter())
}

/// One group: its key, its hash and how many snapshots it has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub key: String,
    pub hash: String,
    pub count: usize,
}

/// The entries' groups, sorted by key.
#[must_use]
pub fn groups(entries: &[Entry], grouping: Grouping) -> Vec<Group> {
    let mut by_key: BTreeMap<String, Vec<&Entry>> = BTreeMap::new();
    for e in entries {
        by_key.entry(grouping.key(&e.name)).or_default().push(e);
    }
    by_key
        .into_iter()
        .map(|(key, members)| Group { hash: hash_of(members.iter().copied()), count: members.len(), key })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, fingerprint: &str) -> Entry {
        Entry {
            name: name.into(),
            platform: String::new(),
            kind: "image".into(),
            fingerprint: fingerprint.into(),
            format: None,
            engine: None,
            threshold: None,
            ignore_anti_aliasing: None,
            ignore: serde_json::json!({ "json_paths": [], "text_patterns": [] }),
        }
    }

    #[test]
    fn groups_names_by_all_but_their_last_two_segments_by_default() {
        let g = Grouping::default();
        assert_eq!(g.key("pdf_engine/forms/w9/page-1"), "pdf_engine/forms");
        assert_eq!(g.key("forms/page-1"), "");
        assert_eq!(g.key("page-1"), "");
        assert_eq!(Grouping::Depth(1).key("pdf_engine/forms/w9/page-1"), "pdf_engine");
        assert_eq!(Grouping::Depth(9).key("pdf_engine/forms/w9/page-1"), "pdf_engine/forms/w9");
    }

    #[test]
    fn hashes_ignore_order_and_change_with_any_field() {
        let a = vec![entry("a/b/c/1", "f1"), entry("a/b/c/2", "f2")];
        let b = vec![entry("a/b/c/2", "f2"), entry("a/b/c/1", "f1")];
        assert_eq!(manifest_hash(&a), manifest_hash(&b));
        let mut changed = a.clone();
        changed[1].threshold = Some(0.1);
        assert_ne!(manifest_hash(&a), manifest_hash(&changed));
        let mut renamed = a.clone();
        renamed[0].platform = "chromium-linux".into();
        assert_ne!(manifest_hash(&a), manifest_hash(&renamed));
    }

    #[test]
    fn a_change_shows_in_its_own_group_only() {
        let before = vec![entry("x/one/a/1", "f1"), entry("x/one/a/2", "f2"), entry("x/two/b/1", "f3")];
        let mut after = before.clone();
        after[2].fingerprint = "f4".into();
        let (b, a) = (groups(&before, Grouping::default()), groups(&after, Grouping::default()));
        assert_eq!(b.iter().map(|g| (g.key.as_str(), g.count)).collect::<Vec<_>>(), [("x/one", 2), ("x/two", 1)]);
        assert_eq!(b[0].hash, a[0].hash);
        assert_ne!(b[1].hash, a[1].hash);
    }
}
