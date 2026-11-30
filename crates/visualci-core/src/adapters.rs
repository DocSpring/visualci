//! Snapshot files from test frameworks, split into named snapshots: Jest and Vitest (`__snapshots__/*.snap`, one
//! snapshot per `exports[...]`), insta (`.snap`, one per file, its YAML header dropped), syrupy (`.ambr`, one per
//! `# name:`) and rspec-snapshot (`__snapshots__/*.snap`, one per file, as it is).

use serde::{Deserialize, Serialize};

use crate::snapshot_text::Format;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Framework {
    Jest,
    Vitest,
    Insta,
    Syrupy,
    RspecSnapshot,
}

impl Framework {
    pub const NAMES: &[&str] = &["jest", "vitest", "insta", "syrupy", "rspec"];

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "jest" => Some(Self::Jest),
            "vitest" => Some(Self::Vitest),
            "insta" => Some(Self::Insta),
            "syrupy" | "ambr" => Some(Self::Syrupy),
            "rspec" | "rspec-snapshot" => Some(Self::RspecSnapshot),
            _ => None,
        }
    }

    /// Whether a file holds several snapshots (so their names include the test's name).
    pub fn many_per_file(self) -> bool {
        matches!(self, Self::Jest | Self::Vitest | Self::Syrupy)
    }

    /// The framework that wrote a snapshot file, from its name and contents. `None` for files that aren't snapshot
    /// files (anything but `.snap` and `.ambr`, and insta's pending `.snap.new`).
    pub fn detect(file_name: &str, content: &str) -> Option<Self> {
        if file_name.ends_with(".ambr") {
            return Some(Self::Syrupy);
        }
        if !file_name.ends_with(".snap") {
            return None;
        }
        let start = content.trim_start_matches('\u{feff}');
        if start.starts_with("// Vitest Snapshot") {
            Some(Self::Vitest)
        } else if start.starts_with("// Jest Snapshot")
            || start.starts_with("exports[`")
            || start.contains("\nexports[`")
        {
            Some(Self::Jest)
        } else if start.starts_with("---\n") && start[4..].contains("\n---\n") {
            Some(Self::Insta)
        } else {
            Some(Self::RspecSnapshot)
        }
    }
}

/// One snapshot from a snapshot file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The test's snapshot name inside the file (`renders a button 1`); empty for one-per-file formats.
    pub name: String,
    pub content: String,
    pub format: Format,
}

/// Split a snapshot file into its snapshots.
///
/// # Errors
/// A message when the file isn't in the framework's format.
pub fn parse(framework: Framework, content: &str) -> Result<Vec<Entry>, String> {
    let content = content.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let entries = match framework {
        Framework::Jest | Framework::Vitest => parse_jest(&content)?,
        Framework::Insta => vec![(String::new(), parse_insta(&content)?)],
        Framework::Syrupy => parse_amber(&content)?,
        Framework::RspecSnapshot => vec![(String::new(), content.clone())],
    };
    Ok(entries.into_iter().map(|(name, content)| Entry { format: sniff(&content), name, content }).collect())
}

/// JSON when the content is a JSON object or array (insta's `assert_json_snapshot!`, a serialized API response),
/// otherwise plain text.
fn sniff(content: &str) -> Format {
    let t = content.trim_start();
    if (t.starts_with('{') || t.starts_with('[')) && serde_json::from_str::<serde_json::Value>(content).is_ok() {
        Format::Json
    } else {
        Format::Text
    }
}

/// Jest's `exports[`name`] = `value`;` entries. Both template literals escape `` ` ``, `\` and `${` with a
/// backslash; multi-line values are wrapped in newlines.
fn parse_jest(content: &str) -> Result<Vec<(String, String)>, String> {
    let chars: Vec<char> = content.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let literal = |i: &mut usize| -> Result<String, String> {
        if chars.get(*i) != Some(&'`') {
            return Err(format!("expected a template literal at character {i}"));
        }
        *i += 1;
        let mut s = String::new();
        loop {
            match chars.get(*i) {
                None => return Err("unterminated template literal".into()),
                Some('\\') => {
                    s.extend(chars.get(*i + 1));
                    *i += 2;
                }
                Some('`') => {
                    *i += 1;
                    return Ok(s);
                }
                Some(&c) => {
                    s.push(c);
                    *i += 1;
                }
            }
        }
    };
    let starts_with = |i: usize, p: &str| p.chars().enumerate().all(|(k, c)| chars.get(i + k) == Some(&c));
    while i < chars.len() {
        let at_line_start = i == 0 || chars[i - 1] == '\n';
        if !(at_line_start && starts_with(i, "exports[")) {
            i += 1;
            continue;
        }
        i += "exports[".len();
        let name = literal(&mut i)?;
        while chars.get(i).is_some_and(|c| c.is_whitespace() || *c == ']' || *c == '=') {
            i += 1;
        }
        let mut value = literal(&mut i)?;
        if value.starts_with('\n') && value.ends_with('\n') && value.len() >= 2 {
            value = value[1..value.len() - 1].to_string();
        }
        out.push((name, value));
    }
    if out.is_empty()
        && !content.trim().is_empty()
        && !content.lines().all(|l| l.trim().is_empty() || l.starts_with("//"))
    {
        return Err("no `exports[...]` entries found".into());
    }
    Ok(out)
}

/// insta: a YAML header between `---` lines, then the snapshot.
fn parse_insta(content: &str) -> Result<String, String> {
    let rest = content.strip_prefix("---\n").ok_or("an insta snapshot starts with a `---` header")?;
    let end = rest.find("\n---\n").ok_or("the insta header has no closing `---`")?;
    let body = &rest[end + 5..];
    Ok(body.strip_suffix('\n').unwrap_or(body).to_string())
}

/// syrupy's amber format: `# name: test_x` then lines indented by two spaces, ending at `# ---`.
fn parse_amber(content: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let mut current: Option<(String, Vec<&str>)> = None;
    for line in content.lines() {
        if let Some(name) = line.strip_prefix("# name: ") {
            if let Some((n, lines)) = current.take() {
                out.push((n, lines.join("\n")));
            }
            current = Some((name.to_string(), Vec::new()));
        } else if line == "# ---" {
            if let Some((n, lines)) = current.take() {
                out.push((n, lines.join("\n")));
            }
        } else if let Some((_, lines)) = current.as_mut() {
            lines.push(line.strip_prefix("  ").unwrap_or(line));
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            return Err(format!("unexpected line outside a snapshot: {line:?}"));
        }
    }
    if let Some((n, lines)) = current {
        out.push((n, lines.join("\n")));
    }
    Ok(out)
}

/// A snapshot's name from its file's path (relative to the directory that was uploaded): the extension and any
/// `__snapshots__` folder dropped, then the test's name for files that hold several.
/// `src/__snapshots__/button.test.tsx.snap` + `renders 1` → `src/button.test.tsx/renders 1`.
pub fn snapshot_name(relative_path: &str, entry_name: &str) -> String {
    let path = relative_path.replace('\\', "/");
    let path = path.strip_suffix(".snap").or_else(|| path.strip_suffix(".ambr")).unwrap_or(&path);
    let parts: Vec<&str> = path.split('/').filter(|p| *p != "__snapshots__" && !p.is_empty()).collect();
    let base = parts.join("/");
    if entry_name.is_empty() { base } else { format!("{base}/{entry_name}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JEST: &str = "// Jest Snapshot v1, https://goo.gl/fbAQLP\n\nexports[`Button renders 1`] = `\n<button\n  className=\"primary\"\n>\n  Save \\`now\\` \\${x}\n</button>\n`;\n\nexports[`Button label 1`] = `\"Save\"`;\n";

    #[test]
    fn splits_jest_and_vitest_files() {
        assert_eq!(Framework::detect("a.test.tsx.snap", JEST), Some(Framework::Jest));
        assert_eq!(Framework::detect("a.snap", "// Vitest Snapshot v1\n"), Some(Framework::Vitest));
        let e = parse(Framework::Jest, JEST).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].name, "Button renders 1");
        assert_eq!(e[0].content, "<button\n  className=\"primary\"\n>\n  Save `now` ${x}\n</button>");
        assert_eq!(e[1].content, "\"Save\"");
        assert_eq!(e[1].format, Format::Text);
        assert!(parse(Framework::Jest, "// Vitest Snapshot v1\n").unwrap().is_empty());
        assert!(parse(Framework::Jest, "exports[`x`] = `oops").is_err());
    }

    #[test]
    fn reads_insta_files() {
        let snap = "---\nsource: src/lib.rs\nexpression: value\n---\n{\n  \"a\": 1\n}\n";
        assert_eq!(Framework::detect("lib__value.snap", snap), Some(Framework::Insta));
        assert_eq!(Framework::detect("lib__value.snap.new", snap), None);
        let e = parse(Framework::Insta, snap).unwrap();
        assert_eq!(e, vec![Entry { name: String::new(), content: "{\n  \"a\": 1\n}".into(), format: Format::Json }]);
        assert!(parse(Framework::Insta, "no header").is_err());
    }

    #[test]
    fn splits_syrupy_amber_files() {
        let ambr = "# serializer version: 1\n# name: test_dict\n  dict({\n    'a': 1,\n  })\n# ---\n# name: test_str\n  'hi'\n# ---\n";
        assert_eq!(Framework::detect("test_x.ambr", ambr), Some(Framework::Syrupy));
        let e = parse(Framework::Syrupy, ambr).unwrap();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].name, "test_dict");
        assert_eq!(e[0].content, "dict({\n  'a': 1,\n})");
        assert_eq!(e[1].content, "'hi'");
    }

    #[test]
    fn rspec_snapshot_files_are_one_snapshot() {
        assert_eq!(Framework::detect("user.snap", "{:id=>1}\n"), Some(Framework::RspecSnapshot));
        let e = parse(Framework::RspecSnapshot, "{\"id\": 1}\n").unwrap();
        assert_eq!(e[0].format, Format::Json);
    }

    #[test]
    fn names_come_from_paths() {
        assert_eq!(
            snapshot_name("src/__snapshots__/button.test.tsx.snap", "renders 1"),
            "src/button.test.tsx/renders 1"
        );
        assert_eq!(snapshot_name("snapshots/lib__value.snap", ""), "snapshots/lib__value");
        assert_eq!(snapshot_name("__snapshots__/test_x.ambr", "test_dict"), "test_x/test_dict");
    }
}
