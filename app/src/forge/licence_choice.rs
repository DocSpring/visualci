//! A licence file that offers a choice of licences in prose (Slint's LICENSE.md: "You can use the Slint framework under
//! ***any*** of the following licenses, at your choice:", then a list of a royalty-free licence, the GNU GPLv3 and a
//! commercial licence, each linking to its text in `LICENSES/`). GitHub says NOASSERTION for such a file, and it isn't
//! any licence word for word.
//!
//! It counts when one of the options is an OSI licence (a decision, 6 Dec 2026: as `A OR B` in an SPDX expression,
//! [`super::spdx_notice`], one OSI choice is enough), and:
//! - the choice is offered to whoever uses it, in a sentence of one shape ([`choice`]): "You can use <what> under any
//!   of the following licenses, at your choice:", `<what>` a few plain words, not a path;
//! - the option's list item links to a file in the repository that is that licence word for word ([`licence_of`]),
//!   names the licence in its link, and adds no restriction of its own ([`plain_item`]);
//! - nothing in the file takes a grant back ([`RETRACTING`]: "all rights reserved", "notwithstanding", "may not" …).
//!
//! What's left, accepted (6 Dec 2026: the pool is free credits, not a legal judgment, and staff correct a project by
//! hand): the file's other prose isn't read beyond [`RETRACTING`], so a restriction in other words ("meant for
//! hobbyists"), the choice offered for part of the project in words the scope check doesn't know, or prose calling
//! the project proprietary isn't seen, nor is an image's text. The OSI option's text must still be in the repository word for word.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, TERMS, detect, osi, words};
use super::spdx_notice::{RESTRICTING, api_path};

/// Markers of struck-out, hidden or footnoted text: [`super::open_source::detect`]'s, and a footnote's `[^`.
const HIDDEN: [&str; 6] = ["~~", "<del", "<s>", "<strike", "<!--", "[^"];

/// Characters besides ASCII a file may have: typographic punctuation. Anything else (zero-width spaces, look-alike
/// letters) could hide a word from the checks.
const TYPOGRAPHIC: [char; 9] =
    ['\u{2014}', '\u{2013}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2026}', '\u{a9}', '\u{a0}'];

/// Phrases that take a grant back or narrow it, anywhere in the file, as whole words ([`prose`]).
const RETRACTING: [&str; 21] = [
    "all rights reserved",
    "notwithstanding",
    "may not",
    "must not",
    "shall not",
    "cannot",
    "can t",
    "not available",
    "not open source",
    "not permitted",
    "prohibited",
    "forbidden",
    "registered",
    "alone",
    "only",
    "exclusively",
    "solely",
    "except",
    "revoke",
    "terminate",
    "unless",
];

/// Words an option's own text may not have, beyond [`RESTRICTING`]: whom or what it's for.
const NARROWING: [&str; 16] = [
    "additional",
    "personal",
    "academic",
    "research",
    "educational",
    "evaluation",
    "nonprofit",
    "nonprofits",
    "profit",
    "business",
    "businesses",
    "companies",
    "individuals",
    "students",
    "never",
    "other",
];

/// The most options read, and the largest linked file.
const MOST_OPTIONS: usize = 6;
const MOST_BYTES: u64 = 200_000;

/// One option: its list item's text and the path its link names, from the repository's root.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub item: String,
    pub path: String,
}

/// An inline link, shown as its text, or a URL: their targets aren't shown as words.
static TARGET: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\[([^\[\]]*)\]\([^()\s]*\)|https?://[^\s()\[\]]+").expect("a valid pattern"));

/// A file's words as one line between spaces, lowercased, without links' targets, Markdown's emphasis or "registered
/// trademark": whole-word phrases are found as ` phrase `.
fn prose(text: &str) -> String {
    let text = TARGET.replace_all(text, "$1").to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    format!(" {} ", words.join(" ")).replace(" registered trademark ", " trademark ")
}

/// The sentence that makes the list a choice, Markdown's emphasis set aside: "You can use <what> under any of the
/// following licenses, at your choice:" ("may", "either", "one", "at your option"). `<what>` is at most eight words,
/// none a path or one of the terms.
fn choice(line: &str) -> bool {
    static CHOICE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^\s*you\s+(?:can|may)\s+use\s+(?P<what>[a-z0-9 '\-]{1,80}?)\s+under\s+(?:any|either|one)\s+(?:one\s+)?of\s+the\s+following\s+licen[cs]es,?\s+at\s+your\s+(?:choice|option)\s*:\s*$",
        )
        .expect("a valid pattern")
    });
    let line = line.replace(['*', '_'], "");
    let Some(c) = CHOICE.captures(&line) else { return false };
    let what = words(&c["what"]);
    what.len() <= 8 && !what.iter().any(|w| TERMS.contains(&w.as_str()) || RESTRICTING.contains(&w.as_str()))
}

/// The options a licence file at `path` offers: the list right after its choice sentence, each item with a link to a
/// file in the repository. `None` when it offers no choice, or says something that takes it back ([`RETRACTING`]).
#[must_use]
pub fn options(path: &str, text: &str) -> Option<Vec<Choice>> {
    static LINK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\[[^\]]*\]\(([^)\s]+)\)").expect("a valid pattern"));
    static ENTITY: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"&(?:#|[A-Za-z]+;)").expect("a valid pattern"));
    // Markup that could break a word up or hide it, outside link targets: emphasis or code inside a word, any HTML
    // tag, a code fence, a `](` that isn't a link, and a tilde (strike-through) outside inline code.
    static MARKUP: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[A-Za-z0-9][*_`]+[A-Za-z0-9]|<|```|\]\(").expect("a valid pattern"));
    let lower = text.to_lowercase();
    let plain = text.chars().all(|c| c.is_ascii() || TYPOGRAPHIC.contains(&c));
    let prose = prose(text);
    static CODE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"`[^`\n]*`").expect("a valid pattern"));
    let shown = TARGET.replace_all(text, "$1");
    // A backslash escapes Markdown, so that a backtick, say, opens no code span: no file needs one.
    let escaped_or_struck = text.contains('\\') || CODE.replace_all(&shown, "").contains('~');
    if !plain
        || escaped_or_struck
        || ENTITY.is_match(text)
        || MARKUP.is_match(&shown)
        || HIDDEN.iter().any(|m| lower.contains(m))
    {
        return None;
    }
    if RETRACTING.iter().any(|p| prose.contains(&format!(" {p} "))) {
        return None;
    }
    // The choice sentence starts its paragraph: a line above it would be part of the same sentence.
    let lines: Vec<&str> = text.lines().collect();
    let at = lines.iter().position(|l| choice(l))?;
    // Indented four spaces or a tab, it would be a code block, shown and not offered.
    if lines[at].starts_with("    ") || lines[at].starts_with('\t') {
        return None;
    }
    if at > 0 && !lines[at - 1].trim().is_empty() && !lines[at - 1].starts_with('#') {
        return None;
    }
    let mut lines = lines[at + 1..].iter().copied().skip_while(|l| l.trim().is_empty());
    let items = list_items(&mut lines);
    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
    let choices: Vec<Choice> = items
        .into_iter()
        .filter_map(|item| {
            let link = LINK.captures(&item)?.get(1)?.as_str().to_string();
            Some(Choice { path: in_repo(dir, &link)?, item })
        })
        .take(MOST_OPTIONS)
        .collect();
    (!choices.is_empty()).then_some(choices)
}

/// A Markdown list's items, from its first line, each with all the text Markdown shows as part of it: its next lines,
/// indented or not, and after a blank line, its indented paragraphs. Ends at a blank line followed by anything else.
fn list_items<'a>(lines: &mut impl Iterator<Item = &'a str>) -> Vec<String> {
    static ITEM: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^(?:\d{1,2}[.)]|[*\-+])\s+").expect("a valid pattern"));
    let mut items: Vec<String> = Vec::new();
    let mut blank = false;
    for line in lines {
        if ITEM.is_match(line) {
            items.push(ITEM.replace(line, "").to_string());
        } else if line.trim().is_empty() {
            blank = true;
            continue;
        } else if items.is_empty() || line.starts_with('#') || (blank && !line.starts_with(char::is_whitespace)) {
            break;
        } else if let Some(last) = items.last_mut() {
            last.push(' ');
            last.push_str(line.trim());
        }
        blank = false;
    }
    items
}

/// A link's path from the repository's root, from the directory of the file it's in: `None` for a link out of the
/// repository (a URL, an absolute path, `..`) or with a query or an escape in it.
fn in_repo(dir: &str, link: &str) -> Option<String> {
    let link = link.split('#').next()?;
    if link.is_empty() || link.contains(':') || link.starts_with('/') || link.contains(['?', '%', '\\']) {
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

/// An option's own words add no restriction: plain ASCII, none of [`RESTRICTING`] or [`NARROWING`] once "at no cost"
/// and "free of charge" are set aside, and its link names the licence it links to (`[GNU GPLv3]` for GPL-3.0-only).
fn plain_item(item: &str, id: &str) -> bool {
    static LINK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\[([^\]]*)\]\([^)]*\)").expect("a valid pattern"));
    if !item.is_ascii() {
        return false;
    }
    let named: Option<Vec<String>> = LINK.captures(item).map(|c| {
        c[1].to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect()
    });
    let family: String = id.chars().take_while(char::is_ascii_alphabetic).collect::<String>().to_lowercase();
    let text = LINK.replace_all(item, "$1").to_lowercase().replace("at no cost", " ").replace("free of charge", " ");
    // The family as a word, or with a version ("gplv3"), not a word that only starts with it ("mitre").
    let names = |w: &str| {
        w.strip_prefix(family.as_str())
            .is_some_and(|v| v.strip_prefix('v').unwrap_or(v).chars().all(|c| c.is_ascii_digit()))
    };
    named.is_some_and(|n| !family.is_empty() && n.iter().any(|w| names(w)))
        && !text.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| RESTRICTING.contains(&w) || NARROWING.contains(&w))
}

/// Read a licence file as a choice of licences: the first OSI option whose text is among `files` word for word and
/// whose item adds nothing, and the note's "read from". `None` when there's none.
#[must_use]
pub fn read(file: &LicenceFile, files: &[LicenceFile]) -> Option<(&'static str, String)> {
    options(&file.path, &file.text)?.into_iter().find_map(|c| {
        let text = &files.iter().find(|f| f.path == c.path)?.text;
        let id = licence_of(text, &c.path).filter(|id| osi(id) && plain_item(&c.item, id))?;
        Some((id, format!("the choice of licences in {}, with {id}'s text in {}", file.path, c.path)))
    })
}

/// The licence a file is word for word: any licence ([`detect`]), or a GNU licence's whole text as SPDX has it, its
/// title, preamble and appendix included, but for the links' `http`/`https` and a `(R)` ([`same_gnu_text`]). Named by
/// the file's name when that names it (`GPL-3.0-only.txt`, `GPL-3.0-or-later.txt`), else "-only".
fn licence_of(text: &str, path: &str) -> Option<&'static str> {
    if let Some(found) = detect(text).filter(|f| f.exact) {
        return Some(found.id);
    }
    let base = ["AGPL-3.0", "LGPL-2.1", "LGPL-3.0", "GPL-2.0", "GPL-3.0"].into_iter().find(|base| {
        spdx::license_id(&format!("{base}-only")).is_some_and(|l| same_gnu_text(&words(text), &words(l.text())))
    })?;
    let name = path.rsplit('/').next()?;
    let stem = [".txt", ".md"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(name);
    let named = [format!("{base}-only"), format!("{base}-or-later")].into_iter().find(|id| stem == id);
    Some(spdx::license_id(&named.unwrap_or_else(|| format!("{base}-only")))?.name)
}

/// Whether two GNU licence texts are the same word for word but for what copies of them vary in: a link's `http` or
/// `https`, and a `(R)`.
fn same_gnu_text(file: &[String], licence: &[String]) -> bool {
    let (mut i, mut j) = (0, 0);
    let scheme = |w: &str| w == "http" || w == "https";
    while i < file.len() || j < licence.len() {
        match (file.get(i).map(String::as_str), licence.get(j).map(String::as_str)) {
            (Some(a), Some(b)) if a == b || (scheme(a) && scheme(b)) => (i, j) = (i + 1, j + 1),
            (Some("r"), _) => i += 1,
            (_, Some("r")) => j += 1,
            _ => return false,
        }
    }
    true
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
