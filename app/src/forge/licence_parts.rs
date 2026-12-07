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
//! What's left (as with copyright lines, [`super::open_source::copyright_notice`]): a heading's few words describing its
//! files, or a holder's name, could still be terms in words none of the checks know ("src/a.png is a licensable
//! asset, used under the MIT license:"). They're short, plain ASCII, of a fixed shape, and checked against
//! [`super::open_source::TERMS`] and [`PROSE`]; a project counted wrongly is corrected by support.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, TERMS, copyright_notice, without_notices, words};

/// Markers of struck-out or hidden text, as [`super::open_source::detect`] refuses them.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// The largest file read this way, and the most parts: reading costs each OSI licence's length for every part.
const MAX_BYTES: usize = 256 * 1024;
const MAX_PARTS: usize = 10;
/// The longest line: the matching window ends at a line's end, so one long line would put the whole file in it.
const MAX_LINE: usize = 8 * 1024;

/// The most words of a copyright holder's name where a BSD licence names its holder ("the Regents of the University of
/// California" has seven).
const HOLDER_WORDS: usize = 8;

/// Words of a name that needn't be capitalised: connectors, and the licence's own "the copyright holder".
const CONNECTORS: [&str; 14] =
    ["of", "the", "and", "de", "du", "la", "von", "van", "der", "copyright", "holder", "holders", "owner", "owners"];

/// What the disclaimers may say where a BSD licence says "the copyright holder(s)": only these words.
const OWNER: [&str; 6] = ["the", "copyright", "holder", "holders", "owner", "owners"];

/// Abbreviations a name's full stop may follow ("Google Inc.").
const ABBREVIATIONS: [&str; 12] = ["inc", "ltd", "co", "corp", "llc", "jr", "sr", "gmbh", "bv", "ag", "pty", "plc"];

/// Words no name has, but a sentence written into a name's place or a heading would.
pub(crate) const PROSE: &[&str] = &[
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
    "on",
    "each",
    "against",
    "others",
    "require",
    "requires",
    "required",
    "royalty",
    "royalties",
    "is",
    "are",
    "need",
    "needs",
    "payment",
    "payments",
    "payable",
    "charge",
    "charges",
    "consent",
    "written",
    "owe",
    "owes",
    "proprietary",
    "evaluation",
    "trial",
    "demanding",
    "demand",
    "banned",
    "ban",
    "bans",
    "in",
    "outside",
    "else",
    "rights",
    "reserved",
    "unlicensed",
    "only",
];

/// One word of a licence's text, or a place a BSD licence names its copyright holder: by name in "Neither the name of
/// the copyright holder nor" ([`name_word`]), only as owner or holder in its disclaimers ([`OWNER`]).
#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Holder,
    Owner,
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
            let most_words = tokens.iter().map(|t| if matches!(t, Token::Word(_)) { 1 } else { HOLDER_WORDS }).sum();
            Licence { id, tokens, may_stop, most_words }
        })
        .filter(|l| !l.tokens.is_empty())
        .collect()
});

/// A licence's words as tokens: in a BSD licence, "the copyright holder" and "the copyright holders" become
/// [`Token::Holder`] after "name of", [`Token::Owner`] elsewhere.
fn tokens(words: &[String], bsd: bool) -> Vec<Token> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let holder = bsd
            && words[i] == "the"
            && words.get(i + 1).is_some_and(|w| w == "copyright")
            && words.get(i + 2).is_some_and(|w| w == "holder" || w == "holders");
        if holder {
            let named = i >= 2 && words[i - 2] == "name" && words[i - 1] == "of";
            out.push(if named { Token::Holder } else { Token::Owner });
            i += 3;
        } else {
            out.push(Token::Word(words[i].clone()));
            i += 1;
        }
    }
    out
}

/// A word of a file, lowercased, and as written when its line is plain ASCII, with what follows it on its line before
/// the next word (spaces set aside).
struct Word {
    lower: String,
    written: Option<String>,
    after: String,
    line: usize,
}

/// A word that may be part of a holder's name: plain ASCII, capitalised unless a connector ("of", "the"), and neither
/// one of the terms nor a word of prose.
fn name_word(word: &Word) -> bool {
    let Some(written) = &word.written else { return false };
    let w = word.lower.as_str();
    let capitalised = written.chars().next().is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    (capitalised || CONNECTORS.contains(&w)) && !TERMS.contains(&w) && !PROSE.contains(&w)
}

/// What may come between a name's words: nothing but a space, or `,` `&` `'` `-`, or an initial's full stop
/// ("John Q. Public"). Anything else (`;`, `!`, `(`, a full stop after a word) starts a sentence.
fn joins_name(word: &Word) -> bool {
    matches!(word.after.as_str(), "" | "," | "&" | "'" | "-") || (word.after == "." && word.lower.len() == 1)
}

/// What may end a name: what may join one, or an abbreviation's full stop ("Google Inc.").
fn ends_name(word: &Word) -> bool {
    joins_name(word) || (word.after == "." && ABBREVIATIONS.contains(&word.lower.as_str()))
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
                    // A name on one line, its words joined as a name's are.
                    for k in 1..=HOLDER_WORDS {
                        let Some(f) = file.get(j + k - 1) else { break };
                        if !name_word(f) || (k > 1 && (f.line != file[j].line || !joins_name(&file[j + k - 2]))) {
                            break;
                        }
                        if ends_name(f) {
                            next.push(j + k);
                        }
                    }
                }
                Token::Owner => {
                    for k in 1..=3 {
                        match file.get(j + k - 1) {
                            Some(f) if OWNER.contains(&f.lower.as_str()) => next.push(j + k),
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

/// A heading above a part after the first that says which files it covers, in plain ASCII, of one shape: paths (with
/// `/` or an extension), "is" or "are", up to six words of what they are, perhaps a path in brackets, then "used under
/// the <Name> license:" (or "licensed", "distributed", "released"), the name capitalised. None of its words, the paths'
/// included, is one of the terms or of [`PROSE`]. The name's words, when it's one.
fn heading(paragraph: &str) -> Option<Vec<String>> {
    static SHAPE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"^(?P<paths>[\w./\-]+(?:,? (?:and )?[\w./\-]+)*) (?:is|are) (?P<what>[A-Za-z0-9' \-]{1,60}?)(?: \((?P<inner>[\w./\-]+)\))?,? (?:used|licensed|distributed|released) under the (?P<name>[A-Za-z0-9 .\-]{1,40}?) licen[cs]e:$",
        )
        .expect("a valid pattern")
    });
    static PATH: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^[\w.\-]*(?:/[\w.\-]+)+$|^[\w\-]+\.[A-Za-z0-9]{1,5}$").expect("a valid pattern")
    });
    if !paragraph.is_ascii() {
        return None;
    }
    let flat = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
    let c = SHAPE.captures(&flat)?;
    let paths: Vec<&str> = c["paths"]
        .split([',', ' '])
        .filter(|p| !p.is_empty() && *p != "and")
        .chain(c.name("inner").map(|m| m.as_str()))
        .collect();
    let (what, name) = (words(&c["what"]), &c["name"]);
    let plain = |w: &String| !TERMS.contains(&w.as_str()) && !PROSE.contains(&w.as_str());
    let fits = paths.iter().all(|p| PATH.is_match(p) && words(p).iter().all(plain))
        && what.len() <= 6
        && what.iter().all(plain)
        && name.split(' ').count() <= 4
        && name.split(' ').all(|w| w.starts_with(|ch: char| ch.is_ascii_uppercase()))
        && words(name).iter().all(plain);
    fits.then(|| words(name))
}

/// The project a copyright line names as a whole, before "Authors" (or "Project", "Contributors", "Developers",
/// "Team"): "Copyright 2015 The Chromium Authors" names "chromium". Empty for any other copyright line.
fn project_name(line: &str) -> Vec<String> {
    let w = words(line);
    let Some((last, before)) = w.split_last() else { return Vec::new() };
    if !["authors", "project", "contributors", "developers", "team"].contains(&last.as_str()) {
        return Vec::new();
    }
    let skip = |w: &&String| ["copyright", "c", "the"].contains(&w.as_str()) || w.chars().all(|c| c.is_ascii_digit());
    before.iter().skip_while(skip).cloned().collect()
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
    if text.lines().any(|l| l.len() > MAX_LINE || (!l.trim().is_empty() && !separator(l) && words(l).is_empty())) {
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
        let named = if found.is_empty() { None } else { heading(paragraph) };
        if named.is_some() {
            rest = rest[paragraph.len()..].trim_start_matches('\n');
        }
        let (id, after) = longest_at(rest)?;
        // The licence a heading names is the one under it, by its own name or by its project's, as its copyright line
        // names it ("Copyright 2015 The Chromium Authors" under "used under the Chromium license:"), never another.
        if let Some(name) = named {
            let licence = spdx::license_id(id)?;
            let part = &rest[..rest.len() - after.len()];
            let own = words(&format!("{} {}", licence.name, licence.full_name));
            let project = part.lines().take(20).filter(|l| copyright_notice(l)).any(|l| project_name(l) == name);
            if !(name.iter().all(|w| own.contains(w)) || project) {
                return None;
            }
        }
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
        // Its notices, then as much as its words could take: the window is cut at a line's end after that many words.
        let cut = |words: usize| line_ends.iter().find(|(_, n)| *n >= words).map_or(text.len(), |(at, _)| *at);
        let Some((start, first)) = notices_end(&text[..cut(licence.most_words)], licence.id) else { continue };
        // Most licences fail on their first word.
        let first_word = first.lines().flat_map(words).next();
        if matches!(&licence.tokens[0], Token::Word(w) if first_word.as_ref() != Some(w)) {
            continue;
        }
        let before = line_ends.iter().take_while(|(at, _)| *at <= start).last().map_or(0, |(_, n)| *n);
        let window = &text[..cut(before + licence.most_words).max(start)];
        let Some((start, body)) = notices_end(window, licence.id) else { continue };
        let lines: Vec<&str> = body.split('\n').collect();
        let mut file = Vec::new();
        for (n, line) in lines.iter().enumerate() {
            let (lower, written) = (words(line), written_words(line));
            let plain = line.is_ascii() && written.len() == lower.len();
            for (i, w) in lower.into_iter().enumerate() {
                let (written, after) =
                    if plain { (Some(written[i].0.clone()), written[i].1.clone()) } else { (None, String::new()) };
                file.push(Word { lower: w, written, after, line: n });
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

/// Where a licence's notices above it end in `text` ([`without_notices`]), and the text from there, with its last
/// newline dropped. `None` when it's all notices.
fn notices_end(text: &str, id: spdx::LicenseId) -> Option<(usize, String)> {
    let body = without_notices(text, id);
    // `without_notices` drops lines from the top and joins the rest: it's the end of `text`, but for the newline that
    // ended it.
    let start = text.len().checked_sub(body.len() + usize::from(text.ends_with('\n')))?;
    (!body.is_empty() && text.get(start..).is_some_and(|t| t.starts_with(&body))).then_some((start, body))
}

/// A line's words as written, split as [`words`] splits them, each with what follows it before the next word, spaces
/// set aside.
fn written_words(line: &str) -> Vec<(String, String)> {
    static MARKER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*(\d{1,2}[.)]|[*\-•]|\(([a-z]|[ivx]{1,4}|\d{1,2})\))\s+").expect("a valid pattern")
    });
    let line = MARKER.replace(line, "");
    let mut out: Vec<(String, String)> = Vec::new();
    let mut word = String::new();
    for c in line.chars() {
        if c.is_alphanumeric() {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            out.push((std::mem::take(&mut word), String::new()));
        }
        if let Some(last) = out.last_mut().filter(|_| !c.is_whitespace()) {
            last.1.push(c);
        }
    }
    if !word.is_empty() {
        out.push((word, String::new()));
    }
    out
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
