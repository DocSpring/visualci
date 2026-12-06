//! A licence file that is several licences' texts one after another (@napi-rs/canvas's LICENSE: MIT, then "---", then
//! "src/svg_doc/broken_image.png is Chromium's broken-image icon (…), used under the Chromium license:" and Chromium's
//! BSD-3-Clause). GitHub says NOASSERTION for such a file, and it isn't any one licence word for word.
//!
//! It counts when the whole file is OSI licences' texts word for word ([`super::open_source::same_words`]'s rules), each
//! with its own notices above it (title, copyright lines), and nothing between them but blank lines, separator lines
//! (`---`) and, above a part after the first, a heading that names the files that part covers ([`heading`]). The first
//! part has no heading: it's the licence of the project itself. Any other text, anywhere, and it doesn't count: words
//! between the parts could restrict them.
//!
//! The BSD licences name their copyright holder in their clauses ("Neither the name of the copyright holder nor …",
//! "IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS …"), and projects put their own name there (Chromium's:
//! "Google LLC", "THE COPYRIGHT OWNER"). SPDX's matching guidelines leave those phrases to vary, so here a name may
//! stand in for them ([`name_word`]).
//!
//! What's left (as with copyright lines, [`super::open_source::copyright_notice`]): a heading's few words of
//! description, or a holder's name, could still be terms that none of the checks know (a heading "src/a.png needs
//! royalty payments, used under the MIT license:"). They're short, plain ASCII and checked against
//! [`super::open_source::TERMS`] and [`PROSE`]; a project counted wrongly is corrected by support.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, TERMS, without_notices, words};

/// Markers of struck-out or hidden text, as [`super::open_source::detect`] refuses them.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// The largest file read this way, and the most parts: reading costs each OSI licence's length for every part.
const MAX_BYTES: usize = 256 * 1024;
const MAX_PARTS: usize = 10;

/// The most words of a copyright holder's name where a BSD licence names its holder ("the Regents of the University of
/// California" has seven).
const HOLDER_WORDS: usize = 8;

/// Words of a name that needn't be capitalised: connectors, and the licence's own "the copyright holder".
const CONNECTORS: [&str; 14] =
    ["of", "the", "and", "de", "du", "la", "von", "van", "der", "copyright", "holder", "holders", "owner", "owners"];

/// Words no name has, but a sentence written into a name's place or a heading would.
const PROSE: [&str; 20] = [
    "to",
    "for",
    "from",
    "who",
    "whom",
    "which",
    "that",
    "if",
    "when",
    "with",
    "by",
    "under",
    "per",
    "require",
    "requires",
    "required",
    "royalty",
    "royalties",
    "is",
    "are",
];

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
    /// The most words of a file it can take: each word, and each holder's place at its longest.
    most_words: usize,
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
            let most_words = tokens.iter().map(|t| if *t == Token::Holder { HOLDER_WORDS } else { 1 }).sum();
            Licence { id, tokens, may_stop, most_words }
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

/// A word of a file, lowercased, and as written when its line is plain ASCII.
struct Word {
    lower: String,
    written: Option<String>,
    line: usize,
}

/// A word that may be part of a holder's name: plain ASCII, capitalised (or all capitals, as a disclaimer is written)
/// unless a connector ("of", "the"), and neither one of the terms nor a word of prose.
fn name_word(word: &Word) -> bool {
    let Some(written) = &word.written else { return false };
    let w = word.lower.as_str();
    let capitalised = written.chars().next().is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    (capitalised || CONNECTORS.contains(&w)) && !TERMS.contains(&w) && !PROSE.contains(&w)
}

/// Where in `file` a licence's `tokens` can end, matched from its start: each word the same, and a holder's place taken
/// by a name of one to [`HOLDER_WORDS`] words ([`name_word`]).
fn ends(tokens: &[Token], file: &[Word]) -> Vec<usize> {
    let mut at = vec![0];
    for token in tokens {
        let mut next = Vec::new();
        for &j in &at {
            match token {
                Token::Word(w) => {
                    if file.get(j).is_some_and(|f| f.lower == *w) {
                        next.push(j + 1);
                    }
                }
                Token::Holder => {
                    for k in 1..=HOLDER_WORDS {
                        match file.get(j + k - 1) {
                            Some(f) if name_word(f) => next.push(j + k),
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

/// A heading above a part after the first that says which files it covers: one paragraph of plain ASCII, naming a path
/// (`src/a.png`, `broken_image.png`), with at most eight other words, ending "used under the <name> license:" (or
/// "licensed", "distributed", "released"). None of its words is one of the terms or of [`PROSE`] but "is".
fn heading(paragraph: &str) -> bool {
    static END: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?is)^(?P<what>.*?),?\s+(?:used|licensed|distributed|released)\s+under\s+(?:the\s+)?(?P<name>[A-Za-z0-9 .\-]{0,40}?)\s*licen[cs]e:\s*$",
        )
        .expect("a valid pattern")
    });
    static PATH: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\(?[\w.\-]*(?:/[\w.\-]+)+\)?,?$|^\(?[\w\-]+\.[A-Za-z0-9]{1,5}\)?,?$")
            .expect("a valid pattern")
    });
    if !paragraph.is_ascii() {
        return false;
    }
    let Some(c) = END.captures(paragraph.trim()) else { return false };
    let (paths, other): (Vec<&str>, Vec<&str>) = c["what"].split_whitespace().partition(|t| PATH.is_match(t));
    let (other, name) = (words(&other.join(" ")), words(&c["name"]));
    let term = |w: &String| TERMS.contains(&w.as_str()) || (PROSE.contains(&w.as_str()) && w != "is");
    !paths.is_empty() && other.len() <= 8 && name.len() <= 5 && !other.iter().chain(&name).any(term)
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
    if text.len() > MAX_BYTES || HIDDEN.iter().any(|m| lower.contains(m)) {
        return None;
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    // A line with no words reads as blank to the matching (notices, `words`): only a separator may be one.
    if text.lines().any(|l| !l.trim().is_empty() && !separator(l) && words(l).is_empty()) {
        return None;
    }
    let mut rest: &str = &text;
    let mut found = Vec::new();
    loop {
        // Separators and blank lines between the parts.
        while let Some(line) = rest.lines().next().filter(|l| l.trim().is_empty() || separator(l)) {
            rest = rest.get(line.len() + 1..).unwrap_or("");
        }
        if rest.is_empty() || found.len() == MAX_PARTS {
            break;
        }
        let paragraph = rest.split("\n\n").next().unwrap_or_default();
        if !found.is_empty() && heading(paragraph) {
            rest = rest[paragraph.len()..].trim_start_matches('\n');
        }
        let (id, after) = longest_at(rest)?;
        found.push(id);
        rest = after;
    }
    (!found.is_empty() && rest.is_empty()).then_some(found)
}

/// The longest OSI licence's text at the start of `text` (after its notices), ending at a line's end, and the text after
/// it. Each licence is matched against only as much of `text` as it could take.
fn longest_at(text: &str) -> Option<(&'static str, &str)> {
    // Each line's end, and the words up to it.
    let mut line_ends = Vec::new();
    let (mut offset, mut count) = (0, 0);
    for line in text.split_inclusive('\n') {
        offset += line.len();
        count += words(line).len();
        line_ends.push((offset, count));
    }
    let mut best: Option<(&'static str, &str)> = None;
    for licence in LICENCES.iter() {
        // Notices above it, then its words: a few dozen words of notices at most.
        let enough = licence.most_words + 64;
        let cut = line_ends.iter().find(|(_, n)| *n >= enough).map_or(text.len(), |(at, _)| *at);
        let window = &text[..cut];
        let body = without_notices(window, licence.id);
        if body.is_empty() {
            continue;
        }
        // `without_notices` drops lines from the top and joins the rest: it's the end of `window`, but for the newline
        // that ended it.
        let Some(start) = window.len().checked_sub(body.len() + usize::from(window.ends_with('\n'))) else {
            continue;
        };
        if !window.get(start..).is_some_and(|w| w.starts_with(&body)) {
            continue;
        }
        let lines: Vec<&str> = body.split('\n').collect();
        let mut file = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            let (lower, written) = (words(line), written_words(line));
            let plain = line.is_ascii() && written.len() == lower.len();
            for (i, w) in lower.into_iter().enumerate() {
                file.push(Word { lower: w, written: plain.then(|| written[i].clone()), line: n });
            }
        }
        let mut candidates = ends(&licence.tokens, &file);
        if let Some(stop) = licence.may_stop {
            candidates.extend(ends(&licence.tokens[..stop], &file));
        }
        // Ending at a line's end: the next word, if any, is on a later line.
        let Some(end) =
            candidates.into_iter().filter(|&e| e > 0 && (e == file.len() || file[e].line != file[e - 1].line)).max()
        else {
            continue;
        };
        let consumed: usize = lines[..=file[end - 1].line].iter().map(|l| l.len() + 1).sum();
        let after = text.get(start + consumed..).unwrap_or("");
        // The longest: the least left after it.
        if best.is_none_or(|(_, left)| after.len() < left.len()) {
            best = Some((licence.id.name, after));
        }
    }
    best
}

/// A line's words as written, split as [`words`] splits them.
fn written_words(line: &str) -> Vec<String> {
    static MARKER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*(\d{1,2}[.)]|[*\-•]|\(([a-z]|[ivx]{1,4}|\d{1,2})\))\s+").expect("a valid pattern")
    });
    MARKER
        .replace(line, "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Read a licence file as licences one after another: the first licence, and the note's "read from". `None` when it
/// isn't.
#[must_use]
pub fn read(file: &LicenceFile) -> Option<(&'static str, String)> {
    let parts = parts(&file.text)?;
    let via = match parts.as_slice() {
        [_] => file.path.clone(),
        _ => format!("{}, which holds {} one after another", file.path, parts.join(", then ")),
    };
    Some((*parts.first()?, via))
}

#[cfg(test)]
#[path = "licence_parts_tests.rs"]
mod tests;
