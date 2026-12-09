//! The licence a repository's package manifest names (package.json's `license`, Cargo.toml's, pyproject.toml's,
//! composer.json's, a gemspec's), read when GitHub can't name the licence (NOASSERTION): the project's own statement of
//! its licence, which counts only where its licence file bears it out ([`super::licence_bundled`]).

use super::open_source::{LicenceFile, osi};
use super::spdx_notice::api_path;

/// The manifests read, in this order, at the repository's root; and a Ruby gem's `<name>.gemspec`. At most
/// [`MOST_MANIFESTS`] of them are fetched.
pub const MANIFESTS: [&str; 4] = ["package.json", "Cargo.toml", "pyproject.toml", "composer.json"];
pub const MOST_MANIFESTS: usize = 2;

/// The OSI licences a manifest's licence field names (SPDX ids), in its order: `name` the manifest's file name, `text`
/// its contents. A choice ("MIT OR Apache-2.0", `["GPL-2.0-only", "MIT"]`, Prawn's gemspec's `%w[Nonstandard
/// GPL-2.0-only GPL-3.0-only]`) names each of its OSI options: one is enough, as for a licence file's choice
/// ([`super::licence_choice`]), and the licence file must still bear one out ([`super::licence_bundled`]). Each entry
/// is one id, or an SPDX expression joined by `OR` ([`choices`]). Empty for licences that all apply (`AND`, `WITH`), free
/// text, or none that's OSI-approved.
#[must_use]
pub fn declared(name: &str, text: &str) -> Vec<&'static str> {
    let Some(entries) = entries(name, text) else { return Vec::new() };
    let mut ids = Vec::new();
    for entry in &entries {
        let Some(choices) = choices(entry) else { return Vec::new() };
        for id in choices.into_iter().filter(|id| osi(id)) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

/// A manifest's licence entries: a string, an array's strings, or a gemspec's list.
fn entries(name: &str, text: &str) -> Option<Vec<String>> {
    Some(if name.ends_with(".json") {
        let json: serde_json::Value = serde_json::from_str(text).ok()?;
        match &json["license"] {
            serde_json::Value::String(s) => vec![s.clone()],
            serde_json::Value::Object(o) => vec![o.get("type")?.as_str()?.to_string()],
            serde_json::Value::Array(a) => a.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<_>>()?,
            _ => return None,
        }
    } else if name.ends_with(".gemspec") {
        // `spec.license = "MIT"`, `s.licenses = ["MIT", "Ruby"]` or `%w[MIT Ruby]`, not commented out.
        let gem = regex::Regex::new(r#"^\w+\.licen[cs]es?\s*=\s*(\[[^\]]*\]|%w\[[^\]]*\]|["'][^"']+["'])\s*$"#).ok()?;
        let mut found = text.lines().filter_map(|l| gem.captures(l.trim()).map(|c| c[1].to_string()));
        let one = found.next()?;
        if found.next().is_some() {
            return None;
        }
        if let Some(words) = one.strip_prefix("%w[") {
            words.trim_end_matches(']').split_whitespace().map(str::to_string).collect()
        } else {
            let quoted = regex::Regex::new(r#"["']([^"']+)["']"#).ok()?;
            quoted.captures_iter(&one).map(|c| c[1].to_string()).collect()
        }
    } else {
        vec![toml_licence(name, text)?]
    })
}

/// The licences one entry offers: a single SPDX id, or an SPDX expression of options joined by `OR`, in brackets or
/// not ("MIT OR (Apache-2.0)"). Only current licences SPDX knows; an option that isn't one ("Proprietary") is left
/// out, and free text ("Proprietary, includes MIT code") names none. `None` when the licences all apply (`AND`,
/// `WITH`).
fn choices(entry: &str) -> Option<Vec<&'static str>> {
    let entry = entry.replace(['(', ')'], " ");
    let words: Vec<&str> = entry.split_whitespace().collect();
    if words.iter().any(|w| *w == "AND" || *w == "WITH") {
        return None;
    }
    let ids = words.split(|w| *w == "OR").filter_map(|option| match option {
        [one] => spdx::license_id(one).filter(|id| !id.is_deprecated()).map(|id| id.name),
        _ => None,
    });
    Some(ids.collect())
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

/// The licences the first manifest at a repository's root that names one names ([`declared`]), and that manifest's
/// name: the root's listing and at most [`MOST_MANIFESTS`] manifests read.
///
/// # Errors
/// When GitHub can't be reached or refuses.
pub async fn declared_in_repo(token: &str, repo_api: &str) -> laravel::Result<Option<(String, Vec<&'static str>)>> {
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
    for name in MANIFESTS.iter().copied().filter(|m| names.contains(m)).chain(gemspec).take(MOST_MANIFESTS) {
        let Some(answer) = get(token, &format!("{repo_api}/contents/{}", api_path(name))).await? else { continue };
        let Some(content) = answer["content"].as_str() else { continue };
        let Ok(bytes) =
            base64::engine::general_purpose::STANDARD.decode(content.split_whitespace().collect::<String>())
        else {
            continue;
        };
        let ids = declared(name, &String::from_utf8_lossy(&bytes));
        if !ids.is_empty() {
            return Ok(Some((name.to_string(), ids)));
        }
    }
    Ok(None)
}

/// What a licence file is read with ([`LicenceFile::read_with`]): the files its licences' texts may be in (a GNU
/// notice's beside it, a choice's where its links say, an SPDX summary's anywhere), and the licence the repository's
/// manifest names, with that manifest's name. A manifest GitHub doesn't give is none: the check goes on without it.
///
/// # Errors
/// When GitHub can't be reached or refuses for the licences' texts.
pub async fn companions(
    token: &str,
    repo_api: &str,
    repo: &serde_json::Value,
    file: &LicenceFile,
) -> laravel::Result<(Vec<LicenceFile>, Option<(String, Vec<&'static str>)>)> {
    let beside = if super::gnu_notice::grant(&file.text).is_some()
        || super::licence_either::grant(&file.text, repo["name"].as_str()).is_some()
    {
        let mut files = super::github_app::root_licence_files(token, repo_api, &file.path).await?;
        // Redmine's notice points to its text in doc/COPYING: read only when no root file is it
        if super::gnu_notice::resolve(file, &files).is_none() {
            files.extend(super::gnu_notice::pointed_files(token, repo_api, file).await?);
        }
        files
    } else {
        let mut texts = super::spdx_notice::texts_in_repo(token, repo_api, repo, &file.text).await?;
        texts.extend(super::licence_choice::texts_in_repo(token, repo_api, file).await?);
        texts
    };
    let manifest = declared_in_repo(token, repo_api).await.unwrap_or_else(|e| {
        tracing::warn!(error = %e, "couldn't read a repository's package manifest");
        None
    });
    Ok((beside, manifest))
}

#[cfg(test)]
#[path = "licence_manifest_tests.rs"]
mod tests;
