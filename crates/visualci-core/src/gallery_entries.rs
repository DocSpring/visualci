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

/// How many screens a warning or an error lists before "+N more".
const LISTED: usize = 3;

/// The gallery screen a screenshot's name shows, by the gallery libraries' built-in dimensions (clients/gallery's
/// SPEC.md, "A shot's name"): its extension, a trailing `2x`, and then a theme (`light`, `dark`), a size (`desktop`,
/// `phone`) and a CSS width (digits) peeled off the end of its last part, each at most once. `screenshots/app/billing/
/// 1440-dark-2x` and `ai-field-setup-dark-1440` are the screens `screenshots/app/billing` and `ai-field-setup`. A name
/// that peels nothing but a width (except `<folder>/<width>`), or peels to nothing with no folder, is its own screen.
#[must_use]
pub fn screen_of(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    let stem = [".png", ".jpg", ".jpeg", ".webp"]
        .iter()
        .find(|ext| lower.ends_with(*ext))
        .map_or(name, |ext| &name[..name.len() - ext.len()]);
    let (folder, last) = stem.rsplit_once('/').map_or(("", stem), |(f, l)| (f, l));
    let mut tokens: Vec<&str> = last.split('-').collect();
    if tokens.len() > 1 && tokens.last() == Some(&"2x") {
        tokens.pop();
    }
    let (mut theme, mut size, mut width) = (false, false, false);
    while let Some(&t) = tokens.last() {
        if !theme && matches!(t, "light" | "dark") {
            theme = true;
        } else if !size && matches!(t, "desktop" | "phone") {
            size = true;
        } else if !width && !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()) {
            width = true;
        } else {
            break;
        }
        tokens.pop();
    }
    let only_width = width && !theme && !size;
    if (only_width && !(tokens.is_empty() && !folder.is_empty())) || (!only_width && !width && !theme && !size) {
        return stem;
    }
    match (folder.is_empty(), tokens.is_empty()) {
        (true, true) => stem,
        (false, true) => folder,
        // The tokens left are the start of `last`, so the key is a prefix of the stem
        _ => &stem[..stem.len() - last.len() + tokens.join("-").len()],
    }
}

/// The screens the names show, each once in order of first appearance, with a folder every one of them starts with
/// left off (`screenshots/`) when there are two or more: what a reader titles, one entry per screen. One screen keeps
/// its whole name, which no other shares.
fn screens<'n>(names: &[&'n str]) -> Vec<&'n str> {
    let mut keys: Vec<&str> = Vec::new();
    for key in names.iter().map(|&n| screen_of(n)) {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    // The longest folder (ending in `/`) every key starts with, leaving each key something after it
    let shared =
        keys.iter().skip(1).fold(keys.first().map_or("", |k| k.rsplit_once('/').map_or("", |(f, _)| f)), |f, k| {
            let mut f = f;
            while !f.is_empty() && !k.starts_with(&format!("{f}/")) {
                f = f.rsplit_once('/').map_or("", |(p, _)| p);
            }
            f
        });
    let cut = if shared.is_empty() || keys.len() < 2 { 0 } else { shared.len() + 1 };
    keys.into_iter().map(|k| &k[cut..]).collect()
}

/// "9 gallery screenshots have no title: ai-field-setup, api-tokens, html-editor +6 more", from the screenshots' names.
fn untitled_line(names: &[&str]) -> String {
    let screens = screens(names);
    let shown = screens.iter().take(LISTED).copied().collect::<Vec<_>>().join(", ");
    let more = match screens.len().saturating_sub(LISTED) {
        0 => String::new(),
        n => format!(" +{n} more"),
    };
    let (noun, verb) = if screens.len() == 1 { ("screenshot", "has") } else { ("screenshots", "have") };
    format!("{} gallery {noun} {verb} no title: {shown}{more}", screens.len())
}

/// The build's warning about untitled screenshots the gallery publishes, if any: one line, counting each screen once
/// however many themes and widths it was taken at, and naming the first few. The build page adds a (?) saying how to
/// title them to a warning with "gallery screenshot(s) has/have no title:" in it.
#[must_use]
pub fn untitled_warning(names: &[&str]) -> Option<String> {
    (!names.is_empty()).then(|| untitled_line(names))
}

/// The error a build fails with under `gallery.strict` when screenshots the gallery publishes have no title.
#[must_use]
pub fn untitled_error(names: &[&str]) -> String {
    format!("gallery.strict is on, and {}. Title them in visualci.yml's gallery.entries.", untitled_line(names))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::GalleryGroup;

    fn gallery(entries: &[(&str, Option<&str>)]) -> Gallery {
        Gallery {
            groups: vec![GalleryGroup { name: "Web".into(), title: None, include: vec!["web/**".into()], pdfs: false }],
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
        let names: Vec<String> = (0..12).map(|i| format!("web/page{i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(
            untitled_warning(&names).unwrap(),
            "12 gallery screenshots have no title: page0, page1, page2 +9 more"
        );
        assert_eq!(untitled_warning(&["home"]).unwrap(), "1 gallery screenshot has no title: home");
        assert!(untitled_warning(&[]).is_none());
        assert_eq!(
            untitled_error(&["web/a"]),
            "gallery.strict is on, and 1 gallery screenshot has no title: web/a. Title them in visualci.yml's gallery.entries."
        );
    }

    #[test]
    fn a_screen_is_counted_once_across_its_themes_and_widths() {
        // DocSpring's: 26 names, each screen at both themes and a width
        let names: Vec<String> = ["ai-field-setup", "api-tokens", "html-editor", "a", "b", "c", "d", "e", "f"]
            .iter()
            .flat_map(|s| ["dark-1440", "light-1440", "light-390"].map(|v| format!("screenshots/{s}-{v}")))
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(
            untitled_warning(&names).unwrap(),
            "9 gallery screenshots have no title: ai-field-setup, api-tokens, html-editor +6 more"
        );
    }

    #[test]
    fn screens_follow_the_gallery_libraries_names() {
        assert_eq!(screen_of("screenshots/app/billing/1440-dark-2x"), "screenshots/app/billing");
        assert_eq!(screen_of("ios/usage-light.png"), "ios/usage");
        assert_eq!(screen_of("pages-edit-changed-light-390"), "pages-edit-changed");
        assert_eq!(screen_of("issues/1440"), "issues");
        assert_eq!(screen_of("home-phone-dark"), "home");
        // Only a width, or nothing left with no folder: the name is its own screen
        assert_eq!(screen_of("overview-1440"), "overview-1440");
        assert_eq!(screen_of("light"), "light");
        assert_eq!(screen_of("home"), "home");
        // One folder shared by every screen is left off; a screen's own folder isn't
        assert_eq!(screens(&["screenshots/app/a/1440-dark", "screenshots/app/b/390-light"]), ["a", "b"]);
        assert_eq!(screens(&["web/x-dark", "ios/x-dark"]), ["web/x", "ios/x"]);
        assert_eq!(screens(&["screenshots/app/billing/1440-dark"]), ["screenshots/app/billing"]);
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
