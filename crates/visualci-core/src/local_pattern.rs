//! The patterns in visualci.yml's `local.snapshots` mappings (sc-12046): where a test run's new files are, and the
//! template that gives each one's reference.
//!
//! A pattern is a path relative to visualci.yml's folder, with `/` between folders, and:
//!
//! - `{name}`: one name, part of a file or folder name (`{name}-received.png`);
//! - `{path}`: one or more folders and a name (`tmp/shots/{path}` matches `tmp/shots/a/b/home.png`);
//! - `{ext}`: an extension, without its dot;
//! - `{page}`: a page number (only in a PDF's page-image reference, `{path}.pdf/page-{page}.png`);
//! - `*`: anything within one name, and `**`: any number of folders.
//!
//! A reference template uses the same placeholders, filled from what the new file's pattern matched, and `{dir}`, the
//! new file's folder. `..` in a template goes up a folder (`{dir}/../{name}-snap.png`), never above visualci.yml's.

use std::collections::BTreeMap;

use regex::Regex;

const PLACEHOLDERS: &[&str] = &["name", "path", "ext", "page"];

/// A compiled pattern.
#[derive(Clone, Debug)]
pub struct Pattern {
    source: String,
    regex: Regex,
    names: Vec<String>,
}

/// What a pattern matched: each placeholder's text, and `dir`, the matched file's folder.
pub type Captures = BTreeMap<String, String>;

fn placeholder(rest: &str) -> Result<(&str, usize), String> {
    let end = rest.find('}').ok_or("a `{` with no `}`")?;
    let name = &rest[1..end];
    Ok((name, end + 1))
}

impl Pattern {
    /// Compiles a pattern.
    ///
    /// # Errors
    /// An absolute path, `..`, an unknown or repeated placeholder, or a `{` with no `}`.
    pub fn parse(source: &str) -> Result<Self, String> {
        let source = source.trim();
        if source.is_empty()
            || source.starts_with('/')
            || source.contains('\\')
            || source.as_bytes().get(1) == Some(&b':')
        {
            return Err(format!("{source:?} must be a relative path with `/` between folders"));
        }
        if source.split('/').any(|part| part == ".." || part == ".") {
            return Err(format!("{source:?} can't use `.` or `..`"));
        }
        let mut regex = String::from("^");
        let mut names = Vec::new();
        let mut rest = source;
        while let Some(c) = rest.chars().next() {
            if let Some(after) = rest.strip_prefix("**/") {
                regex.push_str("(?:[^/]+/)*");
                rest = after;
            } else if rest == "**" {
                regex.push_str(".*");
                rest = "";
            } else if let Some(after) = rest.strip_prefix('*') {
                regex.push_str("[^/]*");
                rest = after;
            } else if c == '{' {
                let (name, len) = placeholder(rest).map_err(|e| format!("{source:?}: {e}"))?;
                if !PLACEHOLDERS.contains(&name) {
                    return Err(format!(
                        "{source:?}: unknown placeholder {{{name}}} (use {{name}}, {{path}}, {{ext}} or {{page}})"
                    ));
                }
                if names.iter().any(|n| n == name) {
                    return Err(format!("{source:?}: {{{name}}} appears twice"));
                }
                regex.push_str(match name {
                    "name" => "(?P<name>[^/]+?)",
                    "path" => "(?P<path>[^/].*?)",
                    "ext" => "(?P<ext>[^/.]+)",
                    _ => "(?P<page>[1-9][0-9]*)",
                });
                names.push(name.to_string());
                rest = &rest[len..];
            } else {
                regex.push_str(&regex::escape(&c.to_string()));
                rest = &rest[c.len_utf8()..];
            }
        }
        regex.push('$');
        let regex = Regex::new(&regex).map_err(|e| format!("{source:?}: {e}"))?;
        Ok(Self { source: source.to_string(), regex, names })
    }

    /// The pattern as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.source
    }

    /// The placeholders it captures.
    #[must_use]
    pub fn placeholders(&self) -> &[String] {
        &self.names
    }

    /// Whether it has wildcards (`*`, `**`): then its matches can't be listed from a template's captures.
    #[must_use]
    pub fn has_wildcards(&self) -> bool {
        self.source.contains('*')
    }

    /// The folders before the first wildcard or placeholder: where to start looking for matches.
    #[must_use]
    pub fn root(&self) -> String {
        let fixed: Vec<&str> = self.source.split('/').take_while(|part| !part.contains(['*', '{'])).collect();
        // The last part is a file name unless the pattern goes on past it
        let folders =
            if fixed.len() == self.source.split('/').count() { &fixed[..fixed.len() - 1] } else { &fixed[..] };
        folders.join("/")
    }

    /// What it matched in `path` (relative, with `/`), or `None`.
    #[must_use]
    pub fn matches(&self, path: &str) -> Option<Captures> {
        let caps = self.regex.captures(path)?;
        let mut out = Captures::new();
        for name in &self.names {
            out.insert(name.clone(), caps.name(name)?.as_str().to_string());
        }
        out.insert("dir".into(), path.rsplit_once('/').map_or(String::new(), |(dir, _)| dir.to_string()));
        Some(out)
    }
}

/// Fills a template's placeholders from `captures` and resolves its `..`: the path it names, relative to visualci.yml's
/// folder.
///
/// # Errors
/// A placeholder the captures don't have, or a path that leaves the folder.
pub fn fill(template: &str, captures: &Captures) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = template.trim();
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let (name, len) = placeholder(&rest[start..]).map_err(|e| format!("{template:?}: {e}"))?;
        let value =
            captures.get(name).ok_or_else(|| format!("{template:?}: {{{name}}} isn't in the new file's pattern"))?;
        out.push_str(value);
        rest = &rest[start + len..];
    }
    out.push_str(rest);
    normalize(&out).ok_or_else(|| format!("{template:?} gives {out:?}, which leaves the repository"))
}

/// `a/./b/../c` as `a/c`; `None` when it's absolute or goes above where it starts.
#[must_use]
pub fn normalize(path: &str) -> Option<String> {
    if path.starts_with('/') || path.contains('\\') || path.as_bytes().get(1) == Some(&b':') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Checks a reference template against its new-file pattern: every placeholder it uses is one the pattern captures
/// (or `{dir}`).
///
/// # Errors
/// Names the placeholder.
pub fn check_template(template: &str, new: &Pattern) -> Result<(), String> {
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let (name, len) = placeholder(&rest[start..]).map_err(|e| format!("{template:?}: {e}"))?;
        if name != "dir" && !new.placeholders().iter().any(|n| n == name) {
            return Err(format!("{template:?} uses {{{name}}}, which {:?} doesn't capture", new.as_str()));
        }
        rest = &rest[start + len..];
    }
    if template.trim().starts_with('/') {
        return Err(format!("{template:?} must be a relative path"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "local_pattern_tests.rs"]
mod tests;
