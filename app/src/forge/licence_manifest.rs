//! A licence file that holds the licence the package manifest names, word for word, with the notices of code it bundles
//! after it (3Dmol.js's LICENSE: "3Dmol.js incorporates code from GLmol, Three.js, and jQuery and is licensed under a
//! BSD-3-Clause license.", the BSD-3-Clause text, then GLmol's, Three.js's and jQuery's notices; its package.json says
//! `"license": "BSD-3-Clause"`). GitHub says NOASSERTION for such a file, and it isn't one licence word for word.
//!
//! It counts when the manifest at the repository's root ([`MANIFESTS`]) names one OSI licence ([`declared`]), and the
//! licence file has that licence's text word for word ([`super::open_source::same_words`]) under at most
//! [`MOST_LINES`] lines, with nothing after it but other licences' texts word for word and notes about the code they
//! cover. The manifest is the project's own statement of its licence, and the file bears it out. Outside the licences'
//! texts, no word may be one that restricts or adds terms ([`TERMS`], [`RESTRICTING`]): "Commercial use requires a paid
//! licence" after the licence and it doesn't count.

use std::sync::LazyLock;

use super::open_source::{LicenceFile, TERMS, detect, osi, same_words, words};
use super::spdx_notice::{RESTRICTING, api_path};

/// The manifests read, in this order, at the repository's root; and a Ruby gem's `<name>.gemspec`.
pub const MANIFESTS: [&str; 4] = ["package.json", "Cargo.toml", "pyproject.toml", "composer.json"];

/// Markers of struck-out or hidden text: [`super::open_source::detect`]'s.
const HIDDEN: [&str; 5] = ["~", "<del", "<s>", "<strike", "<!--"];

/// The largest file read this way, the most lines above the licence, and the longest licence in paragraphs.
const MAX_BYTES: usize = 256 * 1024;
const MOST_LINES: usize = 6;
const MOST_PARAGRAPHS: usize = 80;

/// Words that name a licence, which notes about bundled code need ("License: MIT"), though [`TERMS`] has them.
const NAMING: [&str; 4] = ["license", "licence", "licensed", "licenced"];

/// The one OSI licence a manifest's licence field names (an SPDX id), when it names one: `name` the manifest's file
/// name, `text` its contents. An expression of several licences, or a licence that isn't OSI-approved, is `None`.
#[must_use]
pub fn declared(name: &str, text: &str) -> Option<&'static str> {
    let value = if name.ends_with(".json") {
        let json: serde_json::Value = serde_json::from_str(text).ok()?;
        match &json["license"] {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Object(o) => o.get("type")?.as_str()?.to_string(),
            serde_json::Value::Array(a) if a.len() == 1 => a[0].as_str()?.to_string(),
            _ => return None,
        }
    } else if name.ends_with(".gemspec") {
        let gem = regex::Regex::new(r#"\.licen[cs]es?\s*=\s*(?:\[\s*)?["']([^"']+)["']\s*\]?\s*$"#).ok()?;
        let mut found = text.lines().filter_map(|l| gem.captures(l.trim()).map(|c| c[1].to_string()));
        let one = found.next()?;
        found.next().is_none().then_some(one)?
    } else {
        toml_licence(name, text)?
    };
    let id = spdx::license_id(value.trim())?;
    (osi(id.name) && !id.is_deprecated()).then_some(id.name)
}

/// A TOML manifest's licence: `license = "…"` in Cargo.toml's `[package]`, or pyproject.toml's `[project]` (also
/// `license = { text = "…" }`) or `[tool.poetry]`.
fn toml_licence(name: &str, text: &str) -> Option<String> {
    let sections: &[&str] = if name == "Cargo.toml" { &["[package]"] } else { &["[project]", "[tool.poetry]"] };
    let line = regex::Regex::new(r#"^license\s*=\s*(?:\{\s*text\s*=\s*)?"([^"]+)"\s*\}?\s*$"#).ok()?;
    let mut inside = false;
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = sections.contains(&l);
        } else if inside && let Some(c) = line.captures(l) {
            return Some(c[1].to_string());
        }
    }
    None
}

/// The licence the first manifest at a repository's root names ([`declared`]), and that manifest's name.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn declared_in_repo(token: &str, repo_api: &str) -> laravel::Result<Option<(String, &'static str)>> {
    use base64::Engine;
    let get = super::github_app::get;
    let Some(serde_json::Value::Array(root)) = get(token, &format!("{repo_api}/contents")).await? else {
        return Ok(None);
    };
    let names: Vec<&str> = root
        .iter()
        .filter(|f| f["type"] == "file" && f["size"].as_u64().is_some_and(|s| s <= 200_000))
        .filter_map(|f| f["name"].as_str())
        .collect();
    let gemspec = names.iter().find(|n| n.ends_with(".gemspec")).copied();
    for name in MANIFESTS.iter().copied().filter(|m| names.contains(m)).chain(gemspec) {
        let Some(answer) = get(token, &format!("{repo_api}/contents/{}", api_path(name))).await? else { continue };
        let Some(content) = answer["content"].as_str() else { continue };
        let Ok(bytes) =
            base64::engine::general_purpose::STANDARD.decode(content.split_whitespace().collect::<String>())
        else {
            continue;
        };
        return Ok(declared(name, &String::from_utf8_lossy(&bytes)).map(|id| (name.to_string(), id)));
    }
    Ok(None)
}

/// What a licence file is read with ([`LicenceFile::read_with`]): the files its licences' texts may be in (a GNU
/// notice's beside it, a choice's where its links say, an SPDX summary's anywhere), and the licence the repository's
/// manifest names, with that manifest's name.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn companions(
    token: &str,
    repo_api: &str,
    repo: &serde_json::Value,
    file: &LicenceFile,
) -> laravel::Result<(Vec<LicenceFile>, Option<(String, &'static str)>)> {
    let beside = if super::gnu_notice::grant(&file.text).is_some() {
        super::github_app::root_licence_files(token, repo_api, &file.path).await?
    } else {
        let mut texts = super::spdx_notice::texts_in_repo(token, repo_api, repo, &file.text).await?;
        texts.extend(super::licence_choice::texts_in_repo(token, repo_api, file).await?);
        texts
    };
    Ok((beside, declared_in_repo(token, repo_api).await?))
}

/// Whether a stretch of text outside the licences' texts is plain: none of its words restricts or adds terms.
fn plain(text: &str) -> bool {
    words(text).iter().all(|w| {
        let w = w.as_str();
        NAMING.contains(&w) || !(TERMS.contains(&w) || RESTRICTING.contains(&w))
    })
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

/// The last words of every OSI licence's text: a stretch that ends otherwise isn't one, so isn't read as one.
static ENDINGS: LazyLock<Vec<Vec<String>>> = LazyLock::new(|| {
    spdx::identifiers::LICENSES
        .iter()
        .filter_map(|l| spdx::license_id(l.name))
        .filter(|l| l.is_osi_approved() && !l.is_deprecated())
        .map(|l| words(l.text()))
        .filter(|w| w.len() >= 3)
        .map(|w| w[w.len() - 3..].to_vec())
        .collect()
});

/// Whether a paragraph ends as some OSI licence's text does.
fn ends_a_licence(text: &str) -> bool {
    let w = words(text);
    ENDINGS.iter().any(|end| w.ends_with(end))
}

/// Whether the text is an OSI licence's text word for word.
fn osi_text(text: &str) -> bool {
    detect(text).is_some_and(|d| d.exact && osi(d.id))
}

/// The licence `declared` (an SPDX id the manifest names) when the file holds its text as this module describes.
#[must_use]
pub fn licence(text: &str, declared: &str) -> Option<&'static str> {
    let id = spdx::license_id(declared).filter(|id| osi(id.name))?;
    let lower = text.to_lowercase();
    if text.len() > MAX_BYTES || HIDDEN.iter().any(|m| lower.contains(m)) {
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
            .find(|(_, e)| same_words(&lines[s..*e].join("\n"), id.text(), id))
            .map(|(_, e)| (s, *e))
    })?;
    if !plain(&lines[..start].join("\n")) {
        return None;
    }
    // After it: other licences' texts, each one or more whole paragraphs, the longest first; and plain notes.
    let after: Vec<(usize, usize)> = paras.iter().copied().filter(|(s, _)| *s >= end).collect();
    let mut i = 0;
    while i < after.len() {
        let longest = (i..after.len().min(i + MOST_PARAGRAPHS)).rev().find(|&j| {
            ends_a_licence(&lines[after[j].0..after[j].1].join("\n"))
                && osi_text(&lines[after[i].0..after[j].1].join("\n"))
        });
        match longest {
            Some(j) => i = j + 1,
            None if plain(&lines[after[i].0..after[i].1].join("\n")) => i += 1,
            None => return None,
        }
    }
    Some(id.name)
}

/// Read a licence file under the licence a manifest names (`manifest` its file name, `declared` its licence): the
/// licence, and the note's "read from".
#[must_use]
pub fn read(file: &LicenceFile, manifest: &str, declared: &str) -> Option<(&'static str, String)> {
    let id = licence(&file.text, declared)?;
    Some((id, format!("{} and {manifest}", file.path)))
}

#[cfg(test)]
#[path = "licence_manifest_tests.rs"]
mod tests;
