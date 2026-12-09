//! A licence file that is the licence the package manifest names ([`super::licence_manifest`]), word for word, with the
//! notices of code the project bundles after it (3Dmol.js's LICENSE: "3Dmol.js incorporates code from GLmol, Three.js,
//! and jQuery and is licensed under a BSD-3-Clause license.", the BSD-3-Clause text under a `* 3Dmol.js` heading, then
//! GLmol's, Three.js's and jQuery's notices; its package.json says `"license": "BSD-3-Clause"`). GitHub says
//! NOASSERTION for such a file, and it isn't one licence word for word.
//!
//! It counts when the file has the licence the manifest names word for word ([`super::open_source::same_words`]), and
//! every line around it is of a fixed shape:
//!
//! - above it, at most [`MOST_LINES`]: a copyright line, a heading naming the repository, and "<Project> [incorporates
//!   code from A, B and C and] is licensed under <the licence the manifest names>." ([`SAYS`]);
//! - after it, the bundled code's notices: OSI licences' texts word for word, and lines that are a heading of a few
//!   plain words ([`HEADING`]), a link, a copyright line, "License: MIT or LGPL3" ([`LICENCE_LINE`]), "Contributors:",
//!   a credit ("Robert Hanson for parseXYZ", [`CREDIT`]), or the manifest's licence's id alone.
//!
//! Anything else, anywhere, and it doesn't count: a sentence beside a licence could restrict it ("Redistribution requires
//! our written consent"), and no list of words catches every such sentence. The few free words a heading or a credit
//! has are checked against [`TERMS`], [`RESTRICTING`] and [`NOT_NAMES`]. Only ASCII and typographic punctuation: a
//! zero-width space or a look-alike letter could hide a word from the checks.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, TERMS, copyright_notice, detect, osi, same_words, words};
use super::spdx_notice::RESTRICTING;

/// Markers of struck-out or hidden text: [`super::open_source::detect`]'s.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// Characters besides ASCII a file may have: typographic punctuation.
const TYPOGRAPHIC: [char; 9] =
    ['\u{2014}', '\u{2013}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2026}', '\u{a9}', '\u{a0}'];

/// The largest file read this way, the most lines above the licence, the longest licence in paragraphs, and the most
/// stretches matched against every licence (each costs every OSI licence's length): a file that needs more isn't one.
const MAX_BYTES: usize = 256 * 1024;
pub(crate) const MOST_LINES: usize = 6;
const MOST_PARAGRAPHS: usize = 80;
const MOST_READS: usize = 24;

/// Words a heading's or a credit's few words may not have, beyond [`TERMS`] and [`RESTRICTING`]: verbs, and words of
/// terms none of those lists has.
const NOT_NAMES: &[&str] = &[
    "is",
    "are",
    "be",
    "was",
    "were",
    "will",
    "to",
    "from",
    "with",
    "by",
    "under",
    "per",
    "each",
    "against",
    "if",
    "when",
    "that",
    "which",
    "who",
    "requires",
    "require",
    "required",
    "consent",
    "written",
    "proprietary",
    "confidential",
    "reserved",
    "rights",
    "evaluation",
    "trial",
    "applies",
    "apply",
    "version",
    "versions",
    "later",
    "earlier",
    "subscription",
    "enterprise",
    "edition",
    "internal",
    "approval",
    "agreement",
    "contract",
    "customer",
    "customers",
    "user",
    "users",
    "revoke",
    "revoked",
    "terminate",
    "closed",
    "copyright",
    "owned",
    "owner",
    "need",
    "needs",
    "needed",
    "ask",
    "contact",
    "email",
    "sales",
    "buy",
    "purchase",
    "price",
    "pricing",
    "cost",
    "costs",
    "ok",
    "okay",
    "grant",
    "granted",
    "waived",
    "reserve",
    "owns",
    "do",
    "does",
    "don",
    "doesn",
    "can",
    "cannot",
    "should",
    "might",
    "could",
    "would",
    "please",
    "clause",
    "commons",
    "polyform",
    "shield",
    "sspl",
    "busl",
    "bsl",
    "elastic",
    "nc",
    "nd", // Creative Commons NoDerivatives: spellchecker:disable-line
    "students",
    "student",
    "teachers",
    "education",
    "sponsors",
    "sponsor",
    "patrons",
    "members",
];

fn regex(pattern: &str) -> regex::Regex {
    regex::Regex::new(pattern).expect("a valid pattern")
}

/// "3Dmol.js incorporates code from GLmol, Three.js, and jQuery and is licensed under a BSD-3-Clause license."
static SAYS: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(
        r"^(?P<name>[A-Za-z0-9 ._\-]{1,40}?) (?:incorporates code from (?P<from>[A-Za-z0-9 ._\-,]{1,120}?) and )?is (?:licensed|released|distributed) under (?:a |an |the )?(?P<licence>[A-Za-z0-9 ,.\-]{1,60}?)(?: [Ll]icen[cs]e)?\.?$",
    )
});

/// A bundled component's heading: an optional bullet, a few words, an optional version ("GLmol - Molecular Viewer on
/// WebGL/Javascript (0.47)").
static HEADING: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(r"^(?:[*#\-]+\s*)?(?P<title>[A-Za-z0-9][A-Za-z0-9 ._/\-]{0,60}?)(?:\s*\(v?[0-9][0-9.]*\))?\s*$")
});

/// A link alone on its line.
static LINK: LazyLock<regex::Regex> = LazyLock::new(|| regex(r"^<?https?://[^\s<>]+>?$"));

/// "License: dual license of MIT or LGPL3": the bundled code's licences, by name.
static LICENCE_LINE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex(r"^Licen[cs]e:\s*(?:dual licen[cs]e of\s+)?(?P<ids>[A-Za-z0-9 ,.\-+]{1,80}?)\.?$"));

/// A licence's short name in a [`LICENCE_LINE`]: a name, and perhaps a version ("LGPL3", "GPL-2.0+", "BSD-3-Clause").
static SHORT_NAME: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(r"^(?:MIT|ISC|Zlib|Unlicense|BSD-[234]-Clause|(?:BSD|Apache|MPL|[AL]?GPL)(?:-?v?[0-9](?:\.[0-9])?\+?)?)$")
});

/// "Robert Hanson for parseXYZ, deferred instantiation": a contributor's name, and what for in a few plain words.
static CREDIT: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex(r"^(?P<name>[A-Z][A-Za-z'\-]+(?: [A-Z][A-Za-z'\-]+){0,3})(?: for (?P<what>[A-Za-z0-9 ,]{1,60}))?$")
});

/// The last words of every OSI licence's text, and how many words it has: a stretch that ends otherwise, or is much
/// longer or shorter, isn't one, so isn't matched against them all.
static ENDINGS: LazyLock<Vec<(Vec<String>, usize)>> = LazyLock::new(|| {
    spdx::identifiers::LICENSES
        .iter()
        .filter_map(|l| spdx::license_id(l.name))
        .filter(|l| l.is_osi_approved() && !l.is_deprecated())
        .map(|l| words(l.text()))
        .filter(|w| w.len() >= 3)
        .map(|w| (w[w.len() - 3..].to_vec(), w.len()))
        .collect()
});

/// Whether a stretch could be an OSI licence's text: it ends as one does, with about as many words (a title and
/// copyright lines more, or the licence's own ones fewer).
fn may_be_licence(stretch: &str) -> bool {
    let w = words(stretch);
    ENDINGS.iter().any(|(end, n)| w.ends_with(end) && w.len() + 40 >= *n && w.len() <= n + n / 10 + 40)
}

/// The longest OSI licence's text, and half again: a longer stretch isn't one, so isn't matched against them all.
static LONGEST: LazyLock<usize> = LazyLock::new(|| {
    let most = spdx::identifiers::LICENSES
        .iter()
        .filter_map(|l| spdx::license_id(l.name))
        .filter(|l| l.is_osi_approved() && !l.is_deprecated())
        .map(|l| l.text().len())
        .max()
        .unwrap_or(0);
    most + most / 2
});

/// Whether a word could carry terms.
fn blocked(w: &str) -> bool {
    TERMS.contains(&w) || RESTRICTING.contains(&w) || NOT_NAMES.contains(&w)
}

/// Whether a few words are plain: at most `most`, at least one, none that could carry terms.
fn plain(text: &str, most: usize) -> bool {
    let w = words(text);
    !w.is_empty() && w.len() <= most && !w.iter().any(|w| blocked(w))
}

/// A copyright line ([`copyright_notice`]) none of whose words, but "copyright" and "All rights reserved", could carry
/// terms: `copyright_notice` sets a short bracketed phrase aside ("Copyright 2024 Acme (noncommercial only)").
fn copyright(line: &str) -> bool {
    copyright_notice(line)
        && words(&line.replace("All rights reserved", "").replace("all rights reserved", ""))
            .iter()
            .all(|w| w == "copyright" || !blocked(w))
}

/// Whether two names are the same, case, spaces and punctuation aside.
fn same_name(a: &str, b: &str) -> bool {
    let a = words(a).concat();
    !a.is_empty() && a == words(b).concat()
}

/// A paragraph above the licence: copyright lines and headings naming the repository, or the sentence saying the
/// project is under the licence.
fn above(lines: &[&str], repo: &str, id: spdx::LicenseId) -> bool {
    let notices = lines.iter().all(|l| {
        let l = l.trim();
        copyright(l) || same_name(l.trim_start_matches(['*', '#', '-', ' ']), repo)
    });
    let sentence = lines.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
    notices
        || SAYS.captures(&sentence).is_some_and(|c| {
            let from_ok = c.name("from").is_none_or(|from| {
                from.as_str().split(',').map(|n| n.trim().trim_start_matches("and ").trim()).all(|n| plain(n, 3))
            });
            let said = words(&c["licence"]);
            same_name(&c["name"], repo) && from_ok && (said == words(id.name) || said == words(id.full_name))
        })
}

/// A line of a bundled component's notice.
fn notice_line(line: &str, id: spdx::LicenseId) -> bool {
    let l = line.trim();
    // "(C) Copyright 2011-2012, biochem_fan" is GLmol's copyright line: the mark first, a handle for a name.
    copyright(l)
        || copyright(&l.replacen("(C) Copyright", "Copyright (C)", 1).replace('_', " "))
        || LINK.is_match(l)
        || l == id.name
        || l.trim_end_matches(':') == "Contributors"
        || LICENCE_LINE.captures(l).is_some_and(|c| {
            c["ids"]
                .split([',', ' '])
                .filter(|t| !t.is_empty() && !matches!(*t, "or" | "and"))
                .all(|t| SHORT_NAME.is_match(t) || spdx::license_id(t).is_some_and(|l| osi(l.name)))
        })
        || HEADING.captures(l).is_some_and(|c| plain(&c["title"], 8))
        || CREDIT
            .captures(l)
            .is_some_and(|c| plain(&c["name"], 4) && c.name("what").is_none_or(|w| plain(w.as_str(), 6)))
}

/// The file's lines in paragraphs: each a range of lines, none of them blank.
fn paragraphs(lines: &[&str]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, l) in lines.iter().enumerate() {
        match (l.trim().is_empty(), start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                out.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, lines.len()));
    }
    out
}

#[cfg(test)]
thread_local! {
    /// How many stretches after the licence this thread has run licence detection on, the costly step: what the tests
    /// bound, as wall time would flake on a slow runner.
    static DETECTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Detection is about to run on one stretch (counted in tests).
fn detecting() {
    #[cfg(test)]
    DETECTED.with(|c| c.set(c.get() + 1));
}

/// The licence `declared` (an OSI licence's SPDX id, the manifest's) when the file of repository `repo` is it, with
/// the notices of code it bundles, as this module describes.
#[must_use]
pub fn licence(text: &str, repo: &str, declared: &str) -> Option<&'static str> {
    let id = spdx::license_id(declared).filter(|id| osi(id.name))?;
    let lower = text.to_lowercase();
    if text.len() > MAX_BYTES
        || HIDDEN.iter().any(|m| lower.contains(m))
        || !text.chars().all(|c| c.is_ascii() || TYPOGRAPHIC.contains(&c))
    {
        return None;
    }
    let lines: Vec<&str> = text.lines().collect();
    let paras = paragraphs(&lines);
    // Where the licence starts: a line after at most MOST_LINES others. Where it ends: a paragraph's end.
    let starts = lines.iter().enumerate().filter(|(_, l)| !l.trim().is_empty()).map(|(i, _)| i).take(MOST_LINES + 1);
    let (start, end) = starts.into_iter().find_map(|s| {
        paras
            .iter()
            .filter(|(_, e)| *e > s)
            .take(MOST_PARAGRAPHS)
            .map(|(_, e)| (*e, lines[s..*e].join("\n")))
            .take_while(|(_, stretch)| stretch.len() <= id.text().len() * 3 / 2)
            .find(|(_, stretch)| same_words(stretch, id.text(), id))
            .map(|(e, _)| (s, e))
    })?;
    let head = paragraphs(&lines[..start]);
    if !head.iter().all(|(s, e)| above(&lines[*s..*e], repo, id)) {
        return None;
    }
    let after: Vec<(usize, usize)> = paras.iter().copied().filter(|(s, _)| *s >= end).collect();
    let (mut i, mut reads) = (0, 0);
    while i < after.len() {
        let (s, e) = after[i];
        if lines[s..e].iter().all(|l| notice_line(l, id)) {
            i += 1;
            continue;
        }
        // Another licence's text: one or more whole paragraphs, ending as an OSI licence ends.
        let mut matched = None;
        for j in i..after.len().min(i + MOST_PARAGRAPHS) {
            if lines[s..after[j].1].iter().map(|l| l.len() + 1).sum::<usize>() > *LONGEST {
                break;
            }
            if !may_be_licence(&lines[s..after[j].1].join("\n")) {
                continue;
            }
            reads += 1;
            if reads > MOST_READS {
                return None;
            }
            detecting();
            if detect(&lines[s..after[j].1].join("\n")).is_some_and(|d| d.exact && osi(d.id)) {
                matched = Some(j);
                break;
            }
        }
        i = matched? + 1;
    }
    Some(id.name)
}

/// Read repository `repo`'s licence file under a licence its manifest names (`manifest` the manifest's file name,
/// `declared` its licences, each tried in turn: a choice needs one): the licence, and the note's "read from".
#[must_use]
pub fn read(file: &LicenceFile, repo: &str, manifest: &str, declared: &[&str]) -> Option<(&'static str, String)> {
    let id = declared.iter().find_map(|d| licence(&file.text, repo, d))?;
    Some((id, format!("{} and {manifest}", file.path)))
}

#[cfg(test)]
#[path = "licence_bundled_tests.rs"]
mod tests;
