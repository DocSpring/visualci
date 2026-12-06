//! A licence file that is several licences' texts one after another (@napi-rs/canvas's LICENSE: MIT, then "---", then
//! "src/svg_doc/broken_image.png is Chromium's broken-image icon (…), used under the Chromium license:" and Chromium's
//! BSD-3-Clause). GitHub says NOASSERTION for such a file, and it isn't any one licence word for word.
//!
//! It counts when the whole file is OSI licences' texts word for word ([`super::open_source::same_words`]'s rules), each
//! with its own notices above it (title, copyright lines), with nothing between them but separator lines (`---`) and a
//! heading that says which files a licence covers and ends "used under the … license:" ([`heading`]). Any other text,
//! anywhere, and it doesn't count: words between the parts could restrict them.
//!
//! The BSD licences name their copyright holder in their clauses ("Neither the name of the copyright holder nor …",
//! "IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS …"), and projects put their own name there (Chromium's:
//! "Google LLC", "THE COPYRIGHT OWNER"). SPDX's matching guidelines leave those phrases to vary, so here a short name
//! with none of [`super::open_source::TERMS`]' words may stand in for them.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, TERMS, without_notices, words};

/// Markers of struck-out or hidden text, as [`super::open_source::detect`] refuses them.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// The most words a copyright holder's name may have where a BSD licence names its holder.
const HOLDER_WORDS: usize = 8;

/// The most words of a heading before its "used under the … license:".
const HEADING_WORDS: usize = 40;

/// One word of a licence's text, or the place a BSD licence names its copyright holder.
#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Holder,
}

/// An OSI licence's text as tokens, and where it may stop (Apache-2.0's "END OF TERMS AND CONDITIONS").
struct Licence {
    id: spdx::LicenseId,
    tokens: Vec<Token>,
    may_stop: Option<usize>,
}

static LICENCES: LazyLock<Vec<Licence>> = LazyLock::new(|| {
    spdx::identifiers::LICENSES
        .iter()
        .filter_map(|l| spdx::license_id(l.name))
        .filter(|l| l.is_osi_approved() && !l.is_deprecated())
        .map(|id| {
            let tokens = tokens(&words(&without_notices(id.text(), id)), id.name.starts_with("BSD-"));
            let end = ["end", "of", "terms", "and", "conditions"].map(|w| Token::Word(w.into()));
            let may_stop = tokens.windows(end.len()).position(|w| w == end).map(|at| at + end.len());
            Licence { id, tokens, may_stop }
        })
        .filter(|l| !l.tokens.is_empty())
        .collect()
});

/// A licence's words as tokens: in a BSD licence, "the copyright holder" and "the copyright holders" become
/// [`Token::Holder`].
fn tokens(words: &[String], bsd: bool) -> Vec<Token> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let holder = bsd
            && words[i] == "the"
            && words.get(i + 1).is_some_and(|w| w == "copyright")
            && words.get(i + 2).is_some_and(|w| w == "holder" || w == "holders");
        if holder {
            out.push(Token::Holder);
            i += 3;
        } else {
            out.push(Token::Word(words[i].clone()));
            i += 1;
        }
    }
    out
}

/// Where in `file` (words) a licence's `tokens` can end, matched from its start: each word the same, and a holder's
/// place taken by one to [`HOLDER_WORDS`] words, none of them a term.
fn ends(tokens: &[Token], file: &[String]) -> Vec<usize> {
    let mut at = vec![0];
    for token in tokens {
        let mut next = Vec::new();
        for &j in &at {
            match token {
                Token::Word(w) => {
                    if file.get(j) == Some(w) {
                        next.push(j + 1);
                    }
                }
                Token::Holder => {
                    for k in 1..=HOLDER_WORDS {
                        match file.get(j + k - 1) {
                            Some(w) if !TERMS.contains(&w.as_str()) => next.push(j + k),
                            _ => break,
                        }
                    }
                }
            }
        }
        next.sort_unstable();
        next.dedup();
        if next.is_empty() {
            return next;
        }
        at = next;
    }
    at
}

/// A heading above a licence that says which files it covers: one paragraph, ending "used under the <name> license:"
/// (or "licensed", "distributed", "released"), its other words none of the terms and at most [`HEADING_WORDS`].
fn heading(paragraph: &str) -> bool {
    static END: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?is)^(?P<what>.*?),?\s+(?:used|licensed|distributed|released)\s+under\s+(?:the\s+)?(?P<name>[\p{L}\p{N} .\-]{0,40}?)\s*licen[cs]e:\s*$",
        )
        .expect("a valid pattern")
    });
    let Some(c) = END.captures(paragraph.trim()) else { return false };
    let (what, name) = (words(&c["what"]), words(&c["name"]));
    !what.is_empty()
        && what.len() <= HEADING_WORDS
        && name.len() <= 5
        && !what.iter().chain(&name).any(|w| TERMS.contains(&w.as_str()))
}

/// A line that only separates: `---`, `***`, `===`, `___`.
fn separator(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3 && line.chars().all(|c| matches!(c, '-' | '*' | '=' | '_'))
}

/// The OSI licences a file's text is, one after another, in order. `None` when any of it is something else.
#[must_use]
pub fn parts(text: &str) -> Option<Vec<&'static str>> {
    let lower = text.to_lowercase();
    if HIDDEN.iter().any(|m| lower.contains(m)) {
        return None;
    }
    let text = text.replace("\r\n", "\n");
    let mut rest: &str = &text;
    let mut found = Vec::new();
    loop {
        // Separators and blank lines between the parts.
        while let Some(line) = rest.lines().next().filter(|l| l.trim().is_empty() || separator(l)) {
            rest = rest[line.len()..].strip_prefix('\n').unwrap_or("");
        }
        if rest.is_empty() {
            break;
        }
        let paragraph = rest.split("\n\n").next().unwrap_or_default();
        if heading(paragraph) {
            rest = rest[paragraph.len()..].trim_start_matches('\n');
        }
        let (id, after) = longest_at(rest)?;
        found.push(id);
        rest = after;
    }
    (!found.is_empty()).then_some(found)
}

/// The longest OSI licence's text at the start of `text` (after its notices), ending at a line's end, and the text after
/// it.
fn longest_at(text: &str) -> Option<(&'static str, &str)> {
    let mut best: Option<(&'static str, &str)> = None;
    for licence in LICENCES.iter() {
        let body = without_notices(text, licence.id);
        if body.is_empty() {
            continue;
        }
        // `without_notices` drops lines from the top and joins the rest: it's the end of `text`, but for the newline
        // that ended it.
        let Some(start) = text.len().checked_sub(body.len() + usize::from(text.ends_with('\n'))) else { continue };
        if !text[start..].starts_with(&body) {
            continue;
        }
        let lines: Vec<&str> = body.split('\n').collect();
        let mut file = Vec::new();
        let mut line_of = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            let w = words(line);
            line_of.extend(std::iter::repeat_n(n, w.len()));
            file.extend(w);
        }
        let mut candidates = ends(&licence.tokens, &file);
        if let Some(stop) = licence.may_stop {
            candidates.extend(ends(&licence.tokens[..stop], &file));
        }
        // Ending at a line's end: the next word, if any, is on a later line.
        let Some(end) =
            candidates.into_iter().filter(|&e| e > 0 && (e == file.len() || line_of[e] != line_of[e - 1])).max()
        else {
            continue;
        };
        let last = line_of[end - 1];
        let consumed: usize = lines[..=last].iter().map(|l| l.len() + 1).sum();
        let after = text.get(start + consumed..).unwrap_or("");
        // The longest: the least left after it.
        if best.is_none_or(|(_, left)| after.len() < left.len()) {
            best = Some((licence.id.name, after));
        }
    }
    best
}

/// Read a licence file as licences one after another: the first licence, and the note's "read from". `None` when it
/// isn't.
#[must_use]
pub fn read(file: &LicenceFile) -> Option<(&'static str, String)> {
    let parts = parts(&file.text)?;
    let first = *parts.first()?;
    let via = if parts.len() == 1 {
        format!("{} (its copyright holder named in its clauses)", file.path)
    } else {
        format!("{}, which holds {} one after another", file.path, parts.join(", then "))
    };
    Some((first, via))
}

#[cfg(test)]
#[path = "licence_parts_tests.rs"]
mod tests;
