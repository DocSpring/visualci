//! Whether a licence file is a licence's text word for word ([`same_words`]), with the notices above a licence (its
//! title, copyright lines) set aside: moved out of `open_source` (sc-12722), which re-exports these.

use std::sync::LazyLock;

/// Whether a licence file is a licence's text word for word: the same words in the same order once case, punctuation,
/// whitespace and list markers (`1.`, `*`, `(a)`) are set aside, and each side's leading notices are
/// ([`without_notices`]: its title, copyright lines, "All rights reserved."). A file may stop at the licence's "END OF
/// TERMS AND CONDITIONS" (Apache-2.0 without its appendix on applying it).
#[must_use]
pub fn same_words(file: &str, licence: &str, id: spdx::LicenseId) -> bool {
    let file = words(&without_notices(file, id));
    let licence = words(&without_notices(licence, id));
    if file.is_empty() {
        return false;
    }
    if file == licence {
        return true;
    }
    let end = ["end", "of", "terms", "and", "conditions"];
    licence.windows(end.len()).position(|w| w == end).is_some_and(|at| file == licence[..at + end.len()])
}

/// A text's words, lowercased, without punctuation or a list marker at the start of a line. A link's `https` is `http`:
/// SPDX's matching guidelines leave a link's protocol free (alphaTab's MPL-2.0 has the Mozilla Foundation's
/// `http://mozilla.org/MPL/2.0/`, SPDX's text `https://`).
pub(crate) fn words(text: &str) -> Vec<String> {
    static MARKER: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^\s*(\d{1,2}[.)]|[*\-•]|\(([a-z]|[ivx]{1,4}|\d{1,2})\))\s+").expect("a valid pattern")
    });
    text.lines()
        .flat_map(|line| {
            MARKER
                .replace(line, "")
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(|w| if w == "https" { "http".to_string() } else { w.to_string() })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Words that never appear in a notice set aside: a line with one of them may carry terms, so it stays and has to
/// match the licence.
pub(crate) const TERMS: &[&str] = &[
    "use",
    "used",
    "using",
    "commercial",
    "commercially",
    "noncommercial",
    "non",
    "permit",
    "permits",
    "permitted",
    "permission",
    "prohibit",
    "prohibited",
    "forbid",
    "forbidden",
    "not",
    "no",
    "may",
    "must",
    "shall",
    "except",
    "only",
    "without",
    "unless",
    "until",
    "military",
    "sell",
    "sale",
    "purpose",
    "purposes",
    "restrict",
    "restricted",
    "allowed",
    "allow",
    "paid",
    "license",
    "licence",
    "licensed",
    "licenced",
    "terms",
    "condition",
    "conditions",
    "exclusively",
    "exclusive",
    "excluded",
    "exclude",
    "excluding",
    "individuals",
    "individual",
    "personal",
    "private",
    "companies",
    "company",
    "corporations",
    "corporate",
    "businesses",
    "business",
    "government",
    "governments",
    "ethical",
    "evil",
    "weapons",
    "weapon",
    "pay",
    "fee",
    "fees",
    "ai",
    "training",
    "hobbyists",
    "hobby",
    "nonprofit",
    "educational",
    "academic",
    "research",
    "except",
    "unless",
    "solely",
];

/// A licence text without the notices above it: blank lines, a title made only of the licence's own name (`MIT
/// License`, `The MIT License (MIT)`), copyright notices ([`copyright_notice`]: `Copyright (c) 2014-2015 bpampuch`),
/// a line of years and a name under one (`2016-2026 liborm85`), and "All rights reserved.". Anything else ends the
/// notices, so terms written above a licence, or into its copyright line, stay and have to match.
#[must_use]
pub fn without_notices(text: &str, id: spdx::LicenseId) -> String {
    let mut title_words: Vec<String> = words(&format!("{} {}", id.name, id.full_name));
    title_words.extend(["the", "version", "license", "licence"].map(String::from));
    let mut lines = text.lines().peekable();
    let mut after_copyright = false;
    while let Some(line) = lines.peek() {
        let w = words(line);
        let title = !w.is_empty() && w.len() <= 8 && w.iter().all(|w| title_words.contains(w));
        let copyright = copyright_notice(line);
        let notice = w.is_empty()
            || title
            || w == ["all", "rights", "reserved"]
            || copyright
            || (after_copyright && continuation(line));
        if !notice {
            break;
        }
        after_copyright = copyright || (after_copyright && !w.is_empty());
        lines.next();
    }
    lines.collect::<Vec<_>>().join("\n")
}

/// A copyright notice's shape, and nothing more: `Copyright`, `(c)` or `©`, years, and a name of at most twelve words
/// (letters, digits, `,&'-`, a short part in brackets, an email address or link, "Inc.", "All rights reserved."), none
/// of them [`TERMS`] words. A sentence after the name (`Acme. Commercial use is prohibited.`) isn't a notice. Left (5
/// Dec 2026): terms that are no [`TERMS`] words, written as a name, still read as one; GitHub sets aside every line
/// starting "copyright", so this is stricter, and a project counted wrongly is corrected by support.
#[must_use]
pub fn copyright_notice(line: &str) -> bool {
    static NOTICE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^(?:(?:copyright|\(c\)|©)\s*)+(?:(?:(?:19|20)\d\d(?:\s*[-–]\s*(?:(?:19|20)\d\d|present))?|<year>)\s*,?\s*)*(?:by\s+)?(?P<name>.*)$",
        )
        .expect("a valid pattern")
    });
    let Some(name) = NOTICE.captures(&tidy(line)).and_then(|c| c.name("name")).map(|m| m.as_str().to_string()) else {
        return false;
    };
    plain_name(&name, 12)
}

/// A line of years and a name under a copyright notice (`2016-2026 liborm85`): years first, then at most three words
/// of name, no commas.
#[must_use]
pub fn continuation(line: &str) -> bool {
    static YEARS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"^(?:19|20)\d\d(?:\s*[-–,]\s*(?:19|20)\d\d)*\s+(?P<name>.*)$").expect("a valid pattern")
    });
    let Some(name) = YEARS.captures(&tidy(line)).and_then(|c| c.name("name")).map(|m| m.as_str().to_string()) else {
        return false;
    };
    !name.contains(',') && plain_name(&name, 3)
}

/// A notice line with what a name may carry set aside: email addresses, links, a short part's brackets (its words are
/// checked as the name's), the dot of "Inc." or an initial, a dot inside a word, a closing "All rights reserved.".
fn tidy(line: &str) -> String {
    static EXTRAS: LazyLock<[regex::Regex; 7]> = LazyLock::new(|| {
        [
            regex::Regex::new(r"<[^<>\s]+@[^<>\s]+>|\S+@\S+\.\S+|\(?https?://\S+\)?").expect("a valid pattern"),
            // A letter in brackets after the start (`Acme (R)`): never terms. A first `(c)` stays for the pattern.
            regex::Regex::new(r"(\S)\s*\(\p{L}\)").expect("a valid pattern"),
            regex::Regex::new(r"\((\p{L}{2,}(?:\s\p{L}+)?)\)").expect("a valid pattern"),
            regex::Regex::new(r"(?i)\b(inc|ltd|llc|co|corp|jr|sr|gmbh|bv|ag|pty|plc|\p{L})\.")
                .expect("a valid pattern"),
            regex::Regex::new(r"(\w)\.(\w)").expect("a valid pattern"),
            regex::Regex::new(r"(?i)[.,]?\s*all rights reserved\.?\s*$").expect("a valid pattern"),
            regex::Regex::new(r"\.\s*$").expect("a valid pattern"),
        ]
    });
    let mut line = line.trim().to_string();
    for (i, pattern) in EXTRAS.iter().enumerate() {
        let with = match i {
            1 => "$1 ",
            2 | 3 => "$1",
            4 => "$1$2",
            _ => "",
        };
        line = pattern.replace_all(&line, with).trim().to_string();
    }
    line
}

/// A name and nothing else: at most `most` words of letters, digits and `,&'’<>-` (a placeholder such as `<copyright
/// holders>` included), with none of the [`TERMS`] words.
fn plain_name(name: &str, most: usize) -> bool {
    static NAME: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[\p{L}\p{N} ,&'’<>\-]*$").expect("a valid pattern"));
    let w = words(name);
    NAME.is_match(name) && w.len() <= most && !w.iter().any(|w| TERMS.contains(&w.as_str()))
}
