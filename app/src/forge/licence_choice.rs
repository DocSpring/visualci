//! A licence file that offers a choice of licences in prose (Slint's LICENSE.md: "You can use the Slint framework under
//! ***any*** of the following licenses, at your choice:", then a list of a royalty-free licence, the GNU GPLv3 and a
//! commercial licence, each linking to its text in `LICENSES/`). GitHub says NOASSERTION for such a file, and it isn't
//! any licence word for word.
//!
//! It counts when one of the options is an OSI licence (a decision, 6 Dec 2026: as `A OR B` in an SPDX expression,
//! [`super::spdx_notice`], one OSI choice is enough): the file says the licences are a choice ([`choice`]), the
//! option's list item links to a file in the repository that is an OSI licence word for word, and the item's own
//! words add no restriction ([`plain_item`]: "Permits use … at no cost" passes, "for non-commercial use only"
//! doesn't). The other options and the rest of the file aren't read: whatever they say, the OSI option stays open.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, detect, osi};
use super::spdx_notice::{RESTRICTING, api_path};

/// Markers of struck-out or hidden text, as [`super::open_source::detect`] refuses them.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// The most options read, and the largest linked file.
const MOST_OPTIONS: usize = 6;
const MOST_BYTES: u64 = 200_000;

/// One option: its list item's text and the path its link names, from the repository's root.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub item: String,
    pub path: String,
}

/// The sentence that makes the list a choice: "under any of the following licenses, at your choice:" (or "either",
/// "one", "at your option"), with Markdown's emphasis set aside.
fn choice(line: &str) -> bool {
    static CHOICE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)\bunder\s+(?:any|either|one)\s+(?:one\s+)?of\s+the\s+following\s+licen[cs]es,?\s+at\s+your\s+(?:choice|option)\s*:\s*$",
        )
        .expect("a valid pattern")
    });
    CHOICE.is_match(&line.replace(['*', '_'], ""))
}

/// The options a licence file at `path` offers: the list right after its choice sentence, each item with a link to a
/// file in the repository. `None` when it offers no choice.
#[must_use]
pub fn options(path: &str, text: &str) -> Option<Vec<Choice>> {
    static ITEM: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^(?:\d{1,2}[.)]|[*\-+])\s+").expect("a valid pattern"));
    static LINK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\[[^\]]*\]\(([^)\s]+)\)").expect("a valid pattern"));
    let lower = text.to_lowercase();
    if HIDDEN.iter().any(|m| lower.contains(m)) {
        return None;
    }
    let mut lines = text.lines().skip_while(|l| !choice(l)).skip(1).skip_while(|l| l.trim().is_empty()).peekable();
    let mut items: Vec<String> = Vec::new();
    while let Some(line) = lines.next() {
        if ITEM.is_match(line) {
            items.push(ITEM.replace(line, "").to_string());
        } else if !line.trim().is_empty() && line.starts_with(char::is_whitespace) && !items.is_empty() {
            // An item's next line, indented.
            let last = items.last_mut()?;
            last.push(' ');
            last.push_str(line.trim());
        } else if line.trim().is_empty() && lines.peek().is_some_and(|l| ITEM.is_match(l)) {
            continue;
        } else {
            break;
        }
    }
    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
    let choices: Vec<Choice> = items
        .into_iter()
        .filter_map(|item| {
            let link = LINK.captures(&item)?.get(1)?.as_str().split('#').next()?.to_string();
            Some(Choice { path: in_repo(dir, &link)?, item })
        })
        .take(MOST_OPTIONS)
        .collect();
    (!choices.is_empty()).then_some(choices)
}

/// A link's path from the repository's root, from the directory of the file it's in: `None` for a link out of the
/// repository (a URL, an absolute path, `..`).
fn in_repo(dir: &str, link: &str) -> Option<String> {
    if link.contains("://") || link.starts_with('/') || link.starts_with("mailto:") || link.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for segment in link.split('/') {
        match segment {
            "" | "." => {}
            ".." => return None,
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

/// An option's own words add no restriction: none of [`RESTRICTING`], once its link and "at no cost", "free of charge"
/// are set aside.
fn plain_item(item: &str) -> bool {
    static LINK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\[([^\]]*)\]\([^)]*\)").expect("a valid pattern"));
    let text = LINK.replace_all(item, "$1").to_lowercase();
    if !text.is_ascii() {
        return false;
    }
    let text = text.replace("at no cost", " ").replace("free of charge", " ");
    !text.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| RESTRICTING.contains(&w))
}

/// Read a licence file as a choice of licences: the first OSI option whose text is among `files` word for word and
/// whose item adds nothing, and the note's "read from". `None` when there's none.
#[must_use]
pub fn read(file: &LicenceFile, files: &[LicenceFile]) -> Option<(&'static str, String)> {
    options(&file.path, &file.text)?.into_iter().find_map(|c| {
        let text = &files.iter().find(|f| f.path == c.path)?.text;
        let id = licence_of(text, &c.path).filter(|id| osi(id) && plain_item(&c.item))?;
        Some((id, format!("the choice of licences in {}, with {id}'s text in {}", file.path, c.path)))
    })
}

/// The licence a file is word for word: any licence ([`detect`]), or a GNU licence's terms
/// ([`super::gnu_notice::same_terms`]: its title, address and appendix may differ), named by the file's name when that
/// names it (`GPL-3.0-only.txt`, `GPL-3.0-or-later.txt`), else "-only".
fn licence_of(text: &str, path: &str) -> Option<&'static str> {
    if let Some(found) = detect(text).filter(|f| f.exact) {
        return Some(found.id);
    }
    let base = ["AGPL-3.0", "LGPL-2.1", "LGPL-3.0", "GPL-2.0", "GPL-3.0"]
        .into_iter()
        .find(|base| super::gnu_notice::same_terms(text, base))?;
    let name = path.rsplit('/').next()?;
    let stem = [".txt", ".md"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(name);
    let named = [format!("{base}-only"), format!("{base}-or-later")].into_iter().find(|id| stem == id);
    Some(spdx::license_id(&named.unwrap_or_else(|| format!("{base}-only")))?.name)
}

/// The files a choice of licences links to, from the repository's default branch.
///
/// # Errors
/// When GitHub can't be asked.
pub async fn texts_in_repo(token: &str, repo_api: &str, file: &LicenceFile) -> laravel::Result<Vec<LicenceFile>> {
    use base64::Engine;
    let Some(choices) = options(&file.path, &file.text) else { return Ok(Vec::new()) };
    let mut files = Vec::new();
    for c in choices {
        let get = super::github_app::get;
        let Some(answer) = get(token, &format!("{repo_api}/contents/{}", api_path(&c.path))).await? else { continue };
        let (Some(content), true) =
            (answer["content"].as_str(), answer["size"].as_u64().is_some_and(|s| s <= MOST_BYTES))
        else {
            continue;
        };
        let Ok(bytes) =
            base64::engine::general_purpose::STANDARD.decode(content.split_whitespace().collect::<String>())
        else {
            continue;
        };
        files.push(LicenceFile { path: c.path, text: String::from_utf8_lossy(&bytes).into_owned() });
    }
    Ok(files)
}

#[cfg(test)]
#[path = "licence_choice_tests.rs"]
mod tests;
