//! visualci.yml's `gallery.entries`: a title and a description for the screenshots the gallery publishes, by a
//! snapshot's name or a glob over names. The manifest carries them on each image, and the gallery libraries title each
//! screen, write its alt text and caption it from them. An image with no title gets one made from its name, which a
//! build's warnings point out, or with `gallery.strict` fails the build.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::{Gallery, glob, longest_match};

/// At most this many entries.
pub const MAX_ENTRIES: usize = 2000;
/// A title's most characters.
pub const MAX_TITLE: usize = 200;
/// A description's most characters.
pub const MAX_DESCRIPTION: usize = 1000;

/// One entry: what the gallery shows for the screenshots its key names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryEntry {
    /// The screen's title: its card's heading and its images' alt text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A sentence or two under the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The entries, by snapshot name or glob.
pub type Entries = BTreeMap<String, GalleryEntry>;

impl Gallery {
    /// The entry for a snapshot: the one keyed by its exact name, else the longest glob that matches it.
    #[must_use]
    pub fn entry_of(&self, name: &str) -> Option<&GalleryEntry> {
        self.entries.get(name).or_else(|| longest_match(&self.entries, name))
    }

    /// The names, of those given, that the gallery publishes (a group includes them) without a title in `entries`, in
    /// the order given.
    pub fn untitled<'n>(&self, names: impl IntoIterator<Item = &'n str>) -> Vec<&'n str> {
        names
            .into_iter()
            .filter(|n| self.group_of(n).is_some() && self.entry_of(n).and_then(|e| e.title.as_ref()).is_none())
            .collect()
    }
}

/// # Errors
/// A message naming the first entry with a problem.
pub fn validate(entries: &Entries) -> Result<(), String> {
    if entries.len() > MAX_ENTRIES {
        return Err(format!("gallery.entries: at most {MAX_ENTRIES}"));
    }
    for (key, entry) in entries {
        glob(key).map_err(|e| format!("gallery.entries[{key:?}]: {e}"))?;
        let text = |value: &Option<String>, field: &str, max: usize| match value {
            Some(v) if v.trim().is_empty() || v.chars().count() > max => {
                Err(format!("gallery.entries[{key:?}]: {field} is 1 to {max} characters, or left out"))
            }
            _ => Ok(()),
        };
        text(&entry.title, "title", MAX_TITLE)?;
        text(&entry.description, "description", MAX_DESCRIPTION)?;
    }
    Ok(())
}

/// How many names a warning or an error lists before "and N more".
const LISTED: usize = 10;

/// The names, listed: the first few, then how many more.
fn listed(names: &[&str]) -> String {
    let shown: Vec<String> = names.iter().take(LISTED).map(|n| format!("`{n}`")).collect();
    match names.len().saturating_sub(LISTED) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// The build's warning about untitled screenshots the gallery publishes, if any.
#[must_use]
pub fn untitled_warning(names: &[&str]) -> Option<String> {
    (!names.is_empty()).then(|| {
        format!(
            "{} {} the gallery publishes {} no title in visualci.yml's gallery.entries, so the gallery makes one from \
             the name: {}. Give each a title (and a description) there, or set gallery.strict: true to fail the build \
             instead.",
            names.len(),
            if names.len() == 1 { "screenshot" } else { "screenshots" },
            if names.len() == 1 { "has" } else { "have" },
            listed(names)
        )
    })
}

/// The error a build fails with under `gallery.strict` when screenshots the gallery publishes have no title.
#[must_use]
pub fn untitled_error(names: &[&str]) -> String {
    format!(
        "gallery.strict is on, and {} {} the gallery publishes {} no title in visualci.yml's gallery.entries: {}.",
        names.len(),
        if names.len() == 1 { "screenshot" } else { "screenshots" },
        if names.len() == 1 { "has" } else { "have" },
        listed(names)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GalleryGroup;

    fn gallery(entries: &[(&str, Option<&str>)]) -> Gallery {
        Gallery {
            groups: vec![GalleryGroup { name: "Web".into(), title: None, include: vec!["web/**".into()] }],
            entries: entries
                .iter()
                .map(|(k, t)| ((*k).to_string(), GalleryEntry { title: t.map(str::to_string), description: None }))
                .collect(),
            ..Gallery::default()
        }
    }

    #[test]
    fn an_exact_name_wins_then_the_longest_glob() {
        let g = gallery(&[
            ("web/**", Some("Any")),
            ("web/settings/*", Some("Settings")),
            ("web/settings/new", Some("New")),
        ]);
        let title = |n: &str| g.entry_of(n).and_then(|e| e.title.clone());
        assert_eq!(title("web/settings/new").as_deref(), Some("New"));
        assert_eq!(title("web/settings/old").as_deref(), Some("Settings"));
        assert_eq!(title("web/home").as_deref(), Some("Any"));
        assert_eq!(title("ios/home"), None);
    }

    #[test]
    fn untitled_lists_published_names_without_a_title() {
        let g = gallery(&[("web/home", Some("Home")), ("web/blank", None)]);
        assert_eq!(g.untitled(["web/home", "web/blank", "web/other", "ios/home"]), ["web/blank", "web/other"]);
        let names: Vec<String> = (0..12).map(|i| format!("web/{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let warning = untitled_warning(&names).unwrap();
        assert!(warning.starts_with("12 screenshots the gallery publishes have no title"), "{warning}");
        assert!(warning.contains("`web/9` and 2 more."), "{warning}");
        assert!(untitled_warning(&[]).is_none());
        assert!(untitled_error(&["web/a"]).contains("1 screenshot the gallery publishes has no title"));
    }

    #[test]
    fn entries_are_checked() {
        let one = |key: &str, title: &str| {
            Entries::from([(key.to_string(), GalleryEntry { title: Some(title.to_string()), description: None })])
        };
        assert!(validate(&one("web/**", "Home")).is_ok());
        assert!(validate(&one("web/[", "Home")).unwrap_err().starts_with("gallery.entries[\"web/[\"]"));
        assert!(validate(&one("web/a", " ")).unwrap_err().contains("title is 1 to 200 characters"));
        assert!(validate(&one("web/a", &"x".repeat(201))).is_err());
    }
}
