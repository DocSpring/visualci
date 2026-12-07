//! A licence file that is an OSI licence word for word under a line or two saying so (alphaTab's LICENSE: "alphaTab is
//! licensed under MPL-2.0.", a copyright line, "Check the LICENSE files of the individual packages for further
//! details.", then the Mozilla Public License 2.0). GitHub says NOASSERTION for such a file ("99% alike"), and it isn't
//! the licence word for word.
//!
//! It counts when the rest of the file is an OSI licence word for word ([`super::open_source::detect`]) and every line
//! around it, above or below, is of one of three shapes, at most [`MOST_LINES`] of them:
//!
//! - a copyright line ([`super::open_source::copyright_notice`]), above it only;
//! - "<Project> is licensed under <the licence>." naming that same licence, by its SPDX id or its name, and the project
//!   by the repository's name (case, spaces, `-`, `_` and `.` aside): any other name could be a group of people or an
//!   edition ("Students are licensed under …", "Version 1 is …"); the file must have one;
//! - "Check the LICENSE file(s) … for further details.": a pointer to other licence files, whose words are a fixed few
//!   ([`POINTER`]), since a free one could name terms ("the files of the commercial edition", "in enterprise/").
//!
//! Anything else, anywhere, and it doesn't count: a sentence beside a licence could restrict it. A pointer says other
//! files have terms of their own, which aren't read: the repository's licence is this file's.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, copyright_notice, detect, osi, words};

/// Markers of struck-out or hidden text: [`super::open_source::detect`]'s.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// The largest file read this way, and the most lines around the licence.
const MAX_BYTES: usize = 256 * 1024;
const MOST_LINES: usize = 6;

/// "Check the LICENSE files of the individual packages for further details." and the like: a verb, the licence files
/// (perhaps of a fixed kind of part, or at a path), then "for further details".
static POINTER: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)^(?:please )?(?:check|see|read|refer to) (?:the )?(?:LICEN[CS]E|COPYING|NOTICE)(?:\.\w{1,3})? files?(?: (?:of|in) (?:the |each |every )?(?:individual )?(?:packages?|sub-?packages?|crates?|modules?|directories|directory|folders?|sub-?directories|projects?|components?|libraries|library))? for (?:further|more) (?:details|information)\.?$",
    )
    .expect("a valid pattern")
});

/// "alphaTab is licensed under MPL-2.0.": the project's name and the licence's.
static SAYS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"^(?P<name>[A-Za-z0-9 ._\-]{1,40}?) is (?:licensed|released|distributed) under (?:the )?(?P<licence>[A-Za-z0-9 ,.\-]{1,60}?)(?: [Ll]icen[cs]e)?\.?$",
    )
    .expect("a valid pattern")
});

/// What a line around the licence is.
#[derive(PartialEq)]
enum Line {
    Copyright,
    /// It says the project is under a licence: that licence's words.
    Says(Vec<String>),
    Pointer,
}

/// What a line is, `repo` the repository's name.
fn line(text: &str, repo: &str) -> Option<Line> {
    if POINTER.is_match(text) {
        return Some(Line::Pointer);
    }
    if let Some(c) = SAYS.captures(text).filter(|_| text.is_ascii()) {
        return (words(&c["name"]).concat() == words(repo).concat()).then(|| Line::Says(words(&c["licence"])));
    }
    copyright_notice(text).then_some(Line::Copyright)
}

/// Whether a licence's words name it: its SPDX id's or its full name's.
fn names(said: &[String], id: spdx::LicenseId) -> bool {
    *said == words(id.name) || *said == words(id.full_name)
}

/// The OSI licence a file of repository `repo` is, under (or over) lines saying so. `None` when it isn't that.
#[must_use]
pub fn licence(text: &str, repo: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    if text.len() > MAX_BYTES || HIDDEN.iter().any(|m| lower.contains(m)) {
        return None;
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut around = Vec::new();
    let mut start = 0;
    while let Some(l) = lines.get(start).map(|l| l.trim()) {
        if !l.is_empty() {
            let Some(kind) = line(l, repo) else { break };
            around.push(kind);
        }
        start += 1;
    }
    let mut end = lines.len();
    while end > start {
        let l = lines[end - 1].trim();
        if !l.is_empty() {
            // Below the licence, no copyright line: the licence's own notices are above it.
            match line(l, repo) {
                Some(Line::Copyright) | None => break,
                Some(kind) => around.push(kind),
            }
        }
        end -= 1;
    }
    if around.len() > MOST_LINES || !around.iter().any(|l| matches!(l, Line::Says(_))) {
        return None;
    }
    let found = detect(&lines[start..end].join("\n"))?;
    let id = spdx::license_id(found.id)?;
    let named = around.iter().all(|l| match l {
        Line::Says(said) => names(said, id),
        _ => true,
    });
    (found.exact && osi(found.id) && named).then_some(found.id)
}

/// Read repository `repo`'s licence file as an OSI licence under lines saying so: the licence, and the note's "read
/// from".
#[must_use]
pub fn read(file: &LicenceFile, repo: &str) -> Option<(&'static str, String)> {
    let id = licence(&file.text, repo)?;
    Some((id, format!("{}, under a line saying so", file.path)))
}

#[cfg(test)]
#[path = "licence_preamble_tests.rs"]
mod tests;
