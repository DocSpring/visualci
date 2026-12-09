//! A licence file that is a short summary naming an SPDX licence expression rather than a licence's text (OpenPDF's
//! LICENSE.md: "The SPDX license identifier for OpenPDF licensing is `MPL-2.0 OR LGPL-2.1+`", with the licences' texts
//! in other files). GitHub says NOASSERTION for such a file, and it isn't any licence word for word.
//!
//! It counts when the summary names one expression ([`expression`]), says nothing that could restrict it
//! ([`plain_summary`]), and the expression is satisfied by OSI licences whose texts are in the repository word for word
//! ([`resolve`]): for `A OR B`, either one's text; for `A AND B`, both. A summary's own words aren't a licence, so one
//! that adds a condition ("not for commercial use", "only with permission") doesn't count.

use std::sync::LazyLock;

use super::open_source::LicenceFile;

/// A summary is short: OpenPDF's has 90 words. A longer file is a licence of its own, read as one.
const SUMMARY_WORDS: usize = 200;

/// Words that could make a summary restrict what its expression grants. None of them is needed to name licences.
pub(crate) const RESTRICTING: [&str; 20] = [
    "not",
    "no",
    "except",
    "excluding",
    "only",
    "but",
    "however",
    "unless",
    "commercial",
    "noncommercial",
    "prohibited",
    "forbidden",
    "restricted",
    "restriction",
    "restrictions",
    "permission",
    "fee",
    "fees",
    "royalty",
    "must",
];

static NAMED: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)spdx[- ]licen[sc]e[- ]identifier(?:\s*:|[^`:\n]{0,80}?\bis\b:?)\s*(?:`(?P<quoted>[^`\n]+)`|(?P<bare>[A-Za-z0-9.+\-() /]+))",
    )
    .expect("a valid pattern")
});

/// The SPDX expression a summary names, in its first [`SUMMARY_WORDS`] words: "SPDX-License-Identifier: X" or "The
/// SPDX license identifier for … is `X`". Parsed leniently (`LGPL-2.1+`, `/` for OR). `None` when there's none, it
/// doesn't parse, or two differ.
#[must_use]
pub fn expression(text: &str) -> Option<spdx::Expression> {
    let mut found: Option<spdx::Expression> = None;
    for c in NAMED.captures_iter(text) {
        let named = c.name("quoted").or_else(|| c.name("bare"))?.as_str().trim().trim_end_matches('.');
        let expr = spdx::Expression::parse_mode(named, spdx::ParseMode::LAX).ok()?;
        match &found {
            Some(f) if f.to_string() != expr.to_string() => return None,
            Some(_) => {}
            None => found = Some(expr),
        }
    }
    found
}

/// Whether a summary is short and has none of the [`RESTRICTING`] words, outside its expression and its links
/// (`GPL-2.0-only`, a URL).
#[must_use]
pub fn plain_summary(text: &str) -> bool {
    static LINK: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"https?://\S+|\]\([^)\s]*\)").expect("a valid pattern"));
    let text = LINK.replace_all(&NAMED.replace_all(text, " "), " ").into_owned();
    let words: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    words.len() <= SUMMARY_WORDS && !words.iter().any(|w| RESTRICTING.contains(&w.as_str()))
}

/// A requirement's licence as text is found: its SPDX id without `-only`/`-or-later`/`+` (`LGPL-2.1`, `MPL-2.0`).
fn base(req: &spdx::LicenseReq) -> Option<&'static str> {
    let id = req.license.id()?;
    Some(id.name.trim_end_matches("-or-later").trim_end_matches("-only"))
}

fn is_gnu(base: &str) -> bool {
    ["GPL-", "LGPL-", "AGPL-"].iter().any(|p| base.starts_with(p))
}

/// Whether a file is the licence `base` word for word: a GNU licence by its terms ([`super::gnu_notice::same_terms`]:
/// copies differ in their headers and appendices), any other as SPDX has it ([`super::open_source::same_words`]).
fn is_text_of(file: &str, base: &str) -> bool {
    if is_gnu(base) {
        return super::gnu_notice::same_terms(file, base);
    }
    spdx::license_id(base).is_some_and(|l| super::open_source::same_words(file, l.text(), l))
}

/// What a summary's expression resolves to with the repository's files (`files`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The expression as the summary writes it (`MPL-2.0 OR LGPL-2.1+`).
    pub expression: String,
    /// The first of its licences whose text is in the repository (`LGPL-2.1-or-later`).
    pub licence: &'static str,
    /// The files whose texts satisfied it.
    pub texts: Vec<String>,
}

/// A requirement's licence by its current SPDX id: a GNU licence as `-only` or `-or-later` (`LGPL-2.1+` is
/// `LGPL-2.1-or-later`).
fn full_id(req: &spdx::LicenseReq) -> Option<&'static str> {
    let (base, id) = (base(req)?, req.license.id()?);
    if !is_gnu(base) {
        return Some(id.name);
    }
    let later = id.name.ends_with("-or-later") || matches!(req.license, spdx::LicenseItem::Spdx { or_later: true, .. });
    Some(spdx::license_id(&format!("{base}-{}", if later { "or-later" } else { "only" }))?.name)
}

/// What a summary's expression resolves to with the repository's files (`files`). `None` when the summary names no
/// expression, isn't plain ([`plain_summary`]), or no choice of its OSI licences has every text among `files`.
#[must_use]
pub fn resolve(summary: &LicenceFile, files: &[LicenceFile]) -> Option<Resolved> {
    if !plain_summary(&summary.text) {
        return None;
    }
    let expr = expression(&summary.text)?;
    let text_of = |req: &spdx::LicenseReq| -> Option<&LicenceFile> {
        let base = base(req)?;
        let osi = spdx::license_id(base)
            .or_else(|| spdx::license_id(&format!("{base}-only")))
            .is_some_and(|l| super::open_source::osi(l.name));
        if !osi {
            return None;
        }
        files.iter().find(|f| is_text_of(&f.text, base))
    };
    if !expr.evaluate(|req| text_of(req).is_some()) {
        return None;
    }
    let found: Vec<(&spdx::LicenseReq, &LicenceFile)> =
        expr.requirements().filter_map(|r| Some((&r.req, text_of(&r.req)?))).collect();
    let licence = full_id(found.first()?.0)?;
    let mut texts: Vec<String> = found.iter().map(|(_, f)| f.path.clone()).collect();
    texts.dedup();
    Some(Resolved { expression: expr.to_string(), licence, texts })
}

/// The names to look for an expression's licence texts by: each licence's [`base`] id, lowercased, letters and digits
/// only (`mpl20`, `lgpl21`), as a file's name has them (MPL-2.0.txt, LICENSE-LGPL-2.1.txt, lgpl-2.1.md).
#[must_use]
pub fn text_names(expr: &spdx::Expression) -> Vec<String> {
    let mut names: Vec<String> = expr
        .requirements()
        .filter_map(|r| base(&r.req))
        .map(|b| b.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether a file's path names one of the [`text_names`] (its file name, letters and digits only, contains it).
#[must_use]
pub fn may_be_text(path: &str, names: &[String]) -> bool {
    let name: String =
        path.rsplit('/').next().unwrap_or(path).to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
    names.iter().any(|n| name.contains(n.as_str()))
}

/// How many of a repository's files may be read for an expression's texts, and how large each may be.
const MOST_FILES: usize = 6;
const MOST_BYTES: u64 = 200_000;

/// A path for GitHub's API, each segment percent-encoded.
pub(crate) fn api_path(path: &str) -> String {
    path.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The file at `path` on the repository's default branch, as text, when it's there and up to [`MOST_BYTES`].
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub(crate) async fn file_at(token: &str, repo_api: &str, path: &str) -> laravel::Result<Option<LicenceFile>> {
    use base64::Engine;
    let get = super::github_app::get;
    let Some(answer) = get(token, &format!("{repo_api}/contents/{}", api_path(path))).await? else { return Ok(None) };
    let Some(content) = answer["content"].as_str().filter(|_| answer["size"].as_u64().is_none_or(|s| s <= MOST_BYTES))
    else {
        return Ok(None);
    };
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(content.split_whitespace().collect::<String>())
    else {
        return Ok(None);
    };
    if bytes.len() as u64 > MOST_BYTES {
        return Ok(None);
    }
    Ok(Some(LicenceFile { path: path.to_string(), text: String::from_utf8_lossy(&bytes).into_owned() }))
}

/// An SPDX summary's licence texts in its repository (at [`super::github_app::repo_api`], described by `repo`): the
/// files on its default branch named after one of the expression's licences ([`may_be_text`]), nearest the root
/// first, at most [`MOST_FILES`] of up to [`MOST_BYTES`] each. OpenPDF's are in a module's resources
/// (openpdf-core/src/main/resources/META-INF/MPL-2.0.txt), and its summary's links to them are out of date, so they're
/// found by name, not by link. Nothing when `summary` isn't a plain summary with an expression.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn texts_in_repo(
    token: &str,
    repo_api: &str,
    repo: &serde_json::Value,
    summary: &str,
) -> laravel::Result<Vec<LicenceFile>> {
    use serde_json::Value;
    let (Some(expr), true, Some(branch)) =
        (expression(summary), plain_summary(summary), repo["default_branch"].as_str())
    else {
        return Ok(Vec::new());
    };
    let names = text_names(&expr);
    let get = super::github_app::get;
    let Some(tree) = get(token, &format!("{repo_api}/git/trees/{}?recursive=1", api_path(branch))).await? else {
        return Ok(Vec::new());
    };
    let Value::Array(entries) = &tree["tree"] else { return Ok(Vec::new()) };
    let mut paths: Vec<&str> = entries
        .iter()
        .filter(|e| e["type"] == "blob" && e["size"].as_u64().is_some_and(|s| s <= MOST_BYTES))
        .filter_map(|e| e["path"].as_str())
        .filter(|p| may_be_text(p, &names))
        .collect();
    paths.sort_by_key(|p| (p.matches('/').count(), *p));
    paths.truncate(MOST_FILES);
    let mut files = Vec::new();
    for path in paths {
        files.extend(file_at(token, repo_api, path).await?);
    }
    Ok(files)
}

/// Read a summary as its expression ([`resolve`]): the licence, and the note's "read from".
#[must_use]
pub fn read(summary: &LicenceFile, files: &[LicenceFile]) -> Option<(&'static str, String)> {
    let r = resolve(summary, files)?;
    let via = format!("the SPDX expression {} in {}, with texts in {}", r.expression, summary.path, r.texts.join(", "));
    Some((r.licence, via))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> LicenceFile {
        LicenceFile { path: path.into(), text: text.into() }
    }

    const SUMMARY: &str = include_str!("licences/openpdf-LICENSE.md");

    fn openpdf_texts() -> [LicenceFile; 2] {
        [
            file("openpdf-core/src/main/resources/META-INF/MPL-2.0.txt", include_str!("licences/openpdf-MPL-2.0.txt")),
            file("openpdf-core/src/main/resources/META-INF/LGPL-2.1.md", include_str!("licences/openpdf-LGPL-2.1.md")),
        ]
    }

    #[test]
    fn openpdfs_summary_names_mpl_or_lgpl() {
        assert_eq!(expression(SUMMARY).map(|e| e.to_string()).as_deref(), Some("MPL-2.0 OR LGPL-2.1+"));
        assert!(plain_summary(SUMMARY));
        let names = text_names(&expression(SUMMARY).unwrap());
        assert_eq!(names, ["lgpl21", "mpl20"]);
        assert!(may_be_text("openpdf-core/src/main/resources/META-INF/MPL-2.0.txt", &names));
        assert!(may_be_text("openpdf-html/LICENSE-LGPL-2.1.txt", &names));
        assert!(!may_be_text("openpdf-core/src/main/resources/META-INF/APACHE-LICENSE-2.0.txt", &names));
    }

    fn spdx_text(path: &str, id: &str) -> LicenceFile {
        file(path, spdx::license_id(id).expect("a known licence").text())
    }

    #[test]
    fn openpdfs_summary_counts_with_its_licences_texts() {
        let summary = file("LICENSE.md", SUMMARY);
        let [mpl, lgpl] = openpdf_texts();
        // OpenPDF's LGPL-2.1.md is the licence's terms; its MPL-2.0.txt leaves out section 10.4 and Exhibit B, so it
        // isn't MPL-2.0 word for word. The LGPL is enough for the OR.
        let r = resolve(&summary, &[mpl.clone(), lgpl.clone()]).unwrap();
        assert_eq!((r.expression.as_str(), r.licence), ("MPL-2.0 OR LGPL-2.1+", "LGPL-2.1-or-later"));
        assert_eq!(r.texts, std::slice::from_ref(&lgpl.path));
        assert!(resolve(&summary, std::slice::from_ref(&mpl)).is_none());
        // Either licence's whole text is enough for an OR.
        let whole_mpl = spdx_text("MPL-2.0.txt", "MPL-2.0");
        let r = resolve(&summary, std::slice::from_ref(&whole_mpl)).unwrap();
        assert_eq!((r.licence, r.texts.as_slice()), ("MPL-2.0", ["MPL-2.0.txt".to_string()].as_slice()));
        // Without either text, the summary alone doesn't count.
        assert!(resolve(&summary, &[]).is_none());
        // A changed text isn't the licence.
        let changed = whole_mpl.text.replacen("royalty-free", "non-commercial", 1);
        assert_ne!(changed, whole_mpl.text);
        assert!(resolve(&summary, &[file("MPL-2.0.txt", &changed)]).is_none());
    }

    #[test]
    fn an_and_needs_every_text_and_a_condition_spoils_the_summary() {
        let [_, lgpl] = openpdf_texts();
        let mpl = spdx_text("MPL-2.0.txt", "MPL-2.0");
        let both = file("LICENSE", "SPDX-License-Identifier: MPL-2.0 AND LGPL-2.1-or-later");
        assert!(resolve(&both, std::slice::from_ref(&mpl)).is_none());
        assert_eq!(resolve(&both, &[mpl.clone(), lgpl.clone()]).unwrap().expression, "MPL-2.0 AND LGPL-2.1-or-later");
        // A summary that adds a condition isn't read.
        let restricted = SUMMARY.replace("you may choose", "for non-commercial use you may choose");
        assert!(!plain_summary(&restricted));
        assert!(resolve(&file("LICENSE.md", &restricted), &[mpl.clone(), lgpl.clone()]).is_none());
        // "-only" in the expression and words in a link aren't conditions.
        assert!(plain_summary("SPDX-License-Identifier: GPL-2.0-only\n\nSee [the text](docs/not-only/COPYING)."));
        // A licence that isn't OSI-approved doesn't count, even with its text.
        let cc = file("LICENSE", "SPDX-License-Identifier: CC-BY-NC-4.0");
        let cc_text = file("CC-BY-NC-4.0.txt", spdx::license_id("CC-BY-NC-4.0").unwrap().text());
        assert!(resolve(&cc, &[cc_text]).is_none());
        // No expression, one that doesn't parse, or two that differ: nothing.
        assert!(expression("Licensed under the MIT licence.").is_none());
        assert!(expression("SPDX-License-Identifier: MIT OR NOPE").is_none());
        assert!(expression("SPDX-License-Identifier: MIT\nSPDX-License-Identifier: Apache-2.0").is_none());
        assert_eq!(expression("SPDX-License-Identifier: MIT\n").map(|e| e.to_string()).as_deref(), Some("MIT"));
    }
}
