//! Normalized diffs for text snapshots: plain text, JSON, HTML and serialized component trees.
//!
//! Each format is normalized before it's compared, so a change in key order, attribute order or whitespace isn't a
//! change, and ignore rules blank out volatile values (timestamps, IDs) first:
//!
//! - [`normalize`]: a snapshot in its canonical form (JSON with sorted keys and two-space indents, HTML with sorted
//!   attributes and collapsed whitespace, text with normalized line endings), after the [`IgnoreRules`].
//! - [`json_changes`]: what changed between two JSON values, by path (`items[3].price: 10 → 12`).
//! - [`unified`]: a unified diff of two normalized snapshots, for a test failure's message.
//!
//! ```
//! use snapshot_diff::{normalize, unified, CompiledRules, Format, IgnoreRules};
//!
//! let rules = IgnoreRules { json_paths: vec!["$.created_at".into()], ..Default::default() }.compile().unwrap();
//! let base = normalize(Format::Json, r#"{"total": 65, "created_at": "2026-01-01"}"#, &rules);
//! let head = normalize(Format::Json, r#"{"created_at": "2026-12-02", "total": 71}"#, &rules);
//! assert!(unified(&base.text, &head.text, 3).contains("-  \"total\": 65"));
//! # let _: CompiledRules = rules;
//! ```
//!
//! Used by [VisualCI](https://visualci.com).

use std::fmt::Write as _;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What an ignored value is replaced with.
pub const IGNORED: &str = "[ignored]";

/// How a text snapshot is normalized and diffed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Text,
    Json,
    Html,
}

impl Format {
    pub const ALL: &[&str] = &["text", "json", "html"];

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "text" | "txt" | "plain" => Some(Self::Text),
            "json" => Some(Self::Json),
            "html" | "htm" => Some(Self::Html),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Json => "json",
            Self::Html => "html",
        }
    }

    /// The content type a file of this format is stored with.
    pub fn content_type(self) -> &'static str {
        match self {
            Self::Text => "text/plain",
            Self::Json => "application/json",
            Self::Html => "text/html",
        }
    }

    /// The format from, in order: an explicit type, a content type, a file name's extension. Plain text otherwise.
    pub fn detect(explicit: Option<&str>, content_type: Option<&str>, filename: Option<&str>) -> Self {
        if let Some(f) = explicit.and_then(Self::parse) {
            return f;
        }
        if let Some(ct) = content_type {
            let ct = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
            if ct == "application/json" || ct.ends_with("+json") {
                return Self::Json;
            }
            if ct == "text/html" || ct == "application/xhtml+xml" {
                return Self::Html;
            }
        }
        if let Some(name) = filename {
            let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
            if let Some(f) = Self::parse(ext).filter(|f| *f != Self::Text) {
                return f;
            }
        }
        Self::Text
    }
}

/// Rules for values that change on every run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct IgnoreRules {
    /// JSON paths whose values are ignored: `$.generated_at`, `$.items[*].id`, `$..request_id`, `$["odd key"]`.
    #[serde(default)]
    pub json_paths: Vec<String>,
    /// Regular expressions; matching text is ignored in every text format (after normalization).
    #[serde(default)]
    pub text_patterns: Vec<String>,
}

impl IgnoreRules {
    pub fn is_empty(&self) -> bool {
        self.json_paths.is_empty() && self.text_patterns.is_empty()
    }

    /// # Errors
    /// A message naming the first invalid path or pattern.
    pub fn compile(&self) -> Result<CompiledRules, String> {
        if self.json_paths.len() + self.text_patterns.len() > 200 {
            return Err("at most 200 ignore rules".into());
        }
        // An empty pattern matches between every character, and an empty path names nothing.
        if self.json_paths.iter().chain(&self.text_patterns).any(|p| p.trim().is_empty()) {
            return Err("an ignore rule's JSON path or pattern can't be empty".into());
        }
        let json_paths = self
            .json_paths
            .iter()
            .map(|p| JsonPath::parse(p).map_err(|e| format!("JSON path {p:?}: {e}")))
            .collect::<Result<_, _>>()?;
        let text_patterns = self
            .text_patterns
            .iter()
            .map(|p| regex::RegexBuilder::new(p).size_limit(1 << 20).build().map_err(|e| format!("pattern {p:?}: {e}")))
            .collect::<Result<_, _>>()?;
        Ok(CompiledRules { json_paths, text_patterns })
    }
}

/// Ignore rules, parsed.
#[derive(Clone, Debug, Default)]
pub struct CompiledRules {
    json_paths: Vec<JsonPath>,
    text_patterns: Vec<Regex>,
}

impl CompiledRules {
    /// Add another set's paths and patterns (each set was checked on its own).
    pub fn extend(&mut self, other: Self) {
        self.json_paths.extend(other.json_paths);
        self.text_patterns.extend(other.text_patterns);
    }
}

/// A text snapshot after normalization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Normalized {
    pub text: String,
    /// The format it was normalized as: plain text when JSON didn't parse.
    pub format: Format,
    /// Why it fell back to plain text.
    pub note: Option<String>,
}

/// Normalize a text snapshot: JSON with sorted keys and stable formatting, HTML with sorted attributes and one node
/// per line, and every format with line endings unified and the ignore rules applied.
pub fn normalize(format: Format, raw: &str, rules: &CompiledRules) -> Normalized {
    let raw = raw.replace("\r\n", "\n");
    let (mut text, format, note) = match format {
        Format::Json => match serde_json::from_str::<Value>(&raw) {
            Ok(mut value) => {
                for path in &rules.json_paths {
                    path.ignore(&mut value);
                }
                (pretty_json(&value), Format::Json, None)
            }
            Err(e) => (raw, Format::Text, Some(format!("not valid JSON ({e}), compared as plain text"))),
        },
        Format::Html => (normalize_html(&raw), Format::Html, None),
        Format::Text => (raw, Format::Text, None),
    };
    for pattern in &rules.text_patterns {
        if let std::borrow::Cow::Owned(replaced) = pattern.replace_all(&text, IGNORED) {
            text = replaced;
        }
    }
    Normalized { text, format, note }
}

// ---------------------------------------------------------------------------------------------------------------
// JSON

/// JSON with object keys sorted and two-space indentation, ending in a newline.
pub fn pretty_json(value: &Value) -> String {
    fn write(out: &mut String, v: &Value, depth: usize) {
        let pad = |out: &mut String, d: usize| out.extend(std::iter::repeat_n("  ", d));
        match v {
            Value::Object(map) if !map.is_empty() => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                out.push_str("{\n");
                for (i, k) in keys.iter().enumerate() {
                    pad(out, depth + 1);
                    out.push_str(&Value::String((*k).clone()).to_string());
                    out.push_str(": ");
                    write(out, &map[*k], depth + 1);
                    out.push_str(if i + 1 < keys.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push('}');
            }
            Value::Array(items) if !items.is_empty() => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    pad(out, depth + 1);
                    write(out, item, depth + 1);
                    out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
                }
                pad(out, depth);
                out.push(']');
            }
            other => out.push_str(&other.to_string()),
        }
    }
    let mut out = String::new();
    write(&mut out, value, 0);
    out.push('\n');
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Segment {
    Key(String),
    Index(usize),
    Wildcard,
    /// `..key` or `..*`: the segment at any depth.
    Descendant(Box<Segment>),
}

/// A JSON path for ignore rules: `$`, then `.key`, `["key"]`, `[3]`, `[*]`, `.*` or `..key`. A path without the
/// leading `$` is taken from the root (`generated_at` is `$.generated_at`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonPath(Vec<Segment>);

impl JsonPath {
    /// # Errors
    /// What's wrong with the path.
    pub fn parse(path: &str) -> Result<Self, String> {
        let path = path.trim();
        if path.is_empty() {
            return Err("empty path".into());
        }
        let full = if path.starts_with('$') {
            path.to_string()
        } else if path.starts_with('[') || path.starts_with('.') {
            format!("${path}")
        } else {
            format!("$.{path}")
        };
        let chars: Vec<char> = full.chars().collect();
        let mut i = 1;
        let mut segments = Vec::new();
        let ident = |i: &mut usize| {
            let start = *i;
            while *i < chars.len() && chars[*i] != '.' && chars[*i] != '[' {
                *i += 1;
            }
            chars[start..*i].iter().collect::<String>()
        };
        while i < chars.len() {
            match chars[i] {
                '.' if chars.get(i + 1) == Some(&'.') => {
                    i += 2;
                    let seg = if chars.get(i) == Some(&'[') {
                        bracket(&chars, &mut i)?
                    } else {
                        let name = ident(&mut i);
                        if name.is_empty() {
                            return Err("`..` needs a key after it".into());
                        }
                        if name == "*" { Segment::Wildcard } else { Segment::Key(name) }
                    };
                    segments.push(Segment::Descendant(Box::new(seg)));
                }
                '.' => {
                    i += 1;
                    let name = ident(&mut i);
                    if name.is_empty() {
                        return Err("`.` needs a key after it".into());
                    }
                    segments.push(if name == "*" { Segment::Wildcard } else { Segment::Key(name) });
                }
                '[' => segments.push(bracket(&chars, &mut i)?),
                c => return Err(format!("unexpected {c:?} at {i}")),
            }
        }
        if segments.is_empty() {
            return Err("the whole document can't be ignored".into());
        }
        Ok(Self(segments))
    }

    /// Replace every value this path matches with `"[ignored]"`.
    pub fn ignore(&self, value: &mut Value) {
        apply(value, &self.0);
    }
}

fn bracket(chars: &[char], i: &mut usize) -> Result<Segment, String> {
    *i += 1; // past '['
    let seg = match chars.get(*i) {
        Some('*') => {
            *i += 1;
            Segment::Wildcard
        }
        Some(&q @ ('"' | '\'')) => {
            *i += 1;
            let mut key = String::new();
            loop {
                match chars.get(*i) {
                    None => return Err("unterminated quoted key".into()),
                    Some('\\') => {
                        key.extend(chars.get(*i + 1));
                        *i += 2;
                    }
                    Some(&c) if c == q => {
                        *i += 1;
                        break;
                    }
                    Some(&c) => {
                        key.push(c);
                        *i += 1;
                    }
                }
            }
            Segment::Key(key)
        }
        _ => {
            let start = *i;
            while chars.get(*i).is_some_and(char::is_ascii_digit) {
                *i += 1;
            }
            let digits: String = chars[start..*i].iter().collect();
            Segment::Index(digits.parse().map_err(|_| "expected an index, `*` or a quoted key in `[...]`")?)
        }
    };
    if chars.get(*i) != Some(&']') {
        return Err("expected `]`".into());
    }
    *i += 1;
    Ok(seg)
}

fn apply(value: &mut Value, segments: &[Segment]) {
    let Some((first, rest)) = segments.split_first() else {
        *value = Value::String(IGNORED.into());
        return;
    };
    match first {
        Segment::Key(k) => {
            if let Some(child) = value.as_object_mut().and_then(|m| m.get_mut(k)) {
                apply(child, rest);
            }
        }
        Segment::Index(n) => {
            if let Some(child) = value.as_array_mut().and_then(|a| a.get_mut(*n)) {
                apply(child, rest);
            }
        }
        Segment::Wildcard => match value {
            Value::Object(m) => m.values_mut().for_each(|c| apply(c, rest)),
            Value::Array(a) => a.iter_mut().for_each(|c| apply(c, rest)),
            _ => {}
        },
        Segment::Descendant(inner) => {
            // Deeper matches first, so replacing this level doesn't hide them (and doesn't matter if it does).
            match value {
                Value::Object(m) => m.values_mut().for_each(|c| apply(c, segments)),
                Value::Array(a) => a.iter_mut().for_each(|c| apply(c, segments)),
                _ => {}
            }
            let mut here = vec![(**inner).clone()];
            here.extend_from_slice(rest);
            apply(value, &here);
        }
    }
}

/// One difference between two JSON documents, by path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathChange {
    /// `items[3].price`, or `$` for the whole document.
    pub path: String,
    /// `changed`, `added` or `removed`.
    pub op: String,
    /// The value before (compact JSON, shortened), for `changed` and `removed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// The value after, for `changed` and `added`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

impl PathChange {
    /// `items[3].price: 10 → 12`, `items[4]: added {"id":5}`, `note: removed "x"`.
    pub fn line(&self) -> String {
        match self.op.as_str() {
            "added" => format!("{}: added {}", self.path, self.after.as_deref().unwrap_or("")),
            "removed" => format!("{}: removed {}", self.path, self.before.as_deref().unwrap_or("")),
            _ => format!(
                "{}: {} → {}",
                self.path,
                self.before.as_deref().unwrap_or(""),
                self.after.as_deref().unwrap_or("")
            ),
        }
    }
}

/// The differences between two JSON documents by path, at most `limit` (the bool says whether there were more).
/// Arrays are aligned by their elements, so an inserted element is one addition rather than every later index
/// changing.
pub fn json_changes(base: &Value, head: &Value, limit: usize) -> (Vec<PathChange>, bool) {
    let mut out = Vec::new();
    let mut more = false;
    diff_values(base, head, &mut String::new(), &mut out, limit, &mut more);
    (out, more)
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() <= 80 { s } else { format!("{}…", s.chars().take(79).collect::<String>()) }
}

fn key_path(parent: &str, key: &str) -> String {
    let simple = !key.is_empty()
        && key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '$')
        && !key.starts_with(|c: char| c.is_ascii_digit());
    match (parent.is_empty(), simple) {
        (true, true) => key.to_string(),
        (false, true) => format!("{parent}.{key}"),
        (_, false) => format!("{parent}[{}]", Value::String(key.into())),
    }
}

fn display(path: &str) -> String {
    if path.is_empty() { "$".into() } else { path.to_string() }
}

fn diff_values(
    base: &Value,
    head: &Value,
    path: &mut String,
    out: &mut Vec<PathChange>,
    limit: usize,
    more: &mut bool,
) {
    if base == head {
        return;
    }
    let push = |out: &mut Vec<PathChange>, more: &mut bool, c: PathChange| {
        if out.len() < limit {
            out.push(c);
        } else {
            *more = true;
        }
    };
    match (base, head) {
        (Value::Object(b), Value::Object(h)) => {
            let mut keys: Vec<&String> = b.keys().chain(h.keys().filter(|k| !b.contains_key(*k))).collect();
            keys.sort();
            for k in keys {
                let p = key_path(path, k);
                match (b.get(k), h.get(k)) {
                    (Some(bv), Some(hv)) => {
                        let mut p = p;
                        diff_values(bv, hv, &mut p, out, limit, more);
                    }
                    (Some(bv), None) => push(
                        out,
                        more,
                        PathChange { path: p, op: "removed".into(), before: Some(short(bv)), after: None },
                    ),
                    (None, Some(hv)) => push(
                        out,
                        more,
                        PathChange { path: p, op: "added".into(), before: None, after: Some(short(hv)) },
                    ),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(b), Value::Array(h)) => {
            let removed = |out: &mut Vec<PathChange>, more: &mut bool, range: std::ops::Range<usize>| {
                for (i, v) in b.iter().enumerate().take(range.end).skip(range.start) {
                    let c = PathChange {
                        path: format!("{path}[{i}]"),
                        op: "removed".into(),
                        before: Some(short(v)),
                        after: None,
                    };
                    push(out, more, c);
                }
            };
            let added = |out: &mut Vec<PathChange>, more: &mut bool, range: std::ops::Range<usize>| {
                for (i, v) in h.iter().enumerate().take(range.end).skip(range.start) {
                    let c = PathChange {
                        path: format!("{path}[{i}]"),
                        op: "added".into(),
                        before: None,
                        after: Some(short(v)),
                    };
                    push(out, more, c);
                }
            };
            let bs: Vec<String> = b.iter().map(Value::to_string).collect();
            let hs: Vec<String> = h.iter().map(Value::to_string).collect();
            for op in similar::capture_diff_slices(similar::Algorithm::Myers, &bs, &hs) {
                use similar::DiffOp;
                match op {
                    DiffOp::Equal { .. } => {}
                    DiffOp::Delete { old_index, old_len, .. } => removed(out, more, old_index..old_index + old_len),
                    DiffOp::Insert { new_index, new_len, .. } => added(out, more, new_index..new_index + new_len),
                    DiffOp::Replace { old_index, old_len, new_index, new_len } => {
                        let pairs = old_len.min(new_len);
                        for k in 0..pairs {
                            let mut p = format!("{path}[{}]", new_index + k);
                            diff_values(&b[old_index + k], &h[new_index + k], &mut p, out, limit, more);
                        }
                        removed(out, more, old_index + pairs..old_index + old_len);
                        added(out, more, new_index + pairs..new_index + new_len);
                    }
                }
            }
        }
        _ => push(
            out,
            more,
            PathChange {
                path: display(path),
                op: "changed".into(),
                before: Some(short(base)),
                after: Some(short(head)),
            },
        ),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// HTML

const VOID: &[&str] =
    &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
const RAW: &[&str] = &["script", "style", "pre", "textarea"];
/// Indentation stops growing past this depth, and nesting past `MAX_DEPTH` isn't tracked, so a document of deeply
/// nested tags normalizes in time and space linear in its size (unbounded, `<b>` × 100k made gigabytes).
const MAX_INDENT: usize = 32;
const MAX_DEPTH: usize = 256;

/// Where `needle` (ASCII, lowercase) first appears in `hay`, ignoring ASCII case, without copying `hay`.
fn find_ignore_case(hay: &str, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// HTML with one tag or text node per line, indented by depth, tag and attribute names lowercased, attributes
/// sorted, and whitespace in text collapsed. The contents of `pre`, `textarea`, `script` and `style` are kept as they
/// are. It's lenient: anything it can't parse is kept as text.
pub fn normalize_html(html: &str) -> String {
    let bytes = html.as_bytes();
    let mut out = String::new();
    let mut stack: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut i = 0;

    let line = |out: &mut String, depth: usize, s: &str| {
        out.extend(std::iter::repeat_n("  ", depth.min(MAX_INDENT)));
        out.push_str(s);
        out.push('\n');
    };
    let flush = |out: &mut String, text: &mut String, depth: usize| {
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            line(out, depth, &collapsed);
        }
        text.clear();
    };

    while i < bytes.len() {
        if bytes[i] != b'<' {
            let next = html[i..].find('<').map_or(bytes.len(), |n| i + n);
            text.push_str(&html[i..next]);
            i = next;
            continue;
        }
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            flush(&mut out, &mut text, stack.len());
            let end = rest.find("-->").map_or(rest.len(), |n| n + 3);
            let body = rest[4..end.saturating_sub(3).max(4)].split_whitespace().collect::<Vec<_>>().join(" ");
            line(&mut out, stack.len(), &format!("<!-- {body} -->"));
            i += end;
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            flush(&mut out, &mut text, stack.len());
            let end = rest.find('>').map_or(rest.len(), |n| n + 1);
            line(&mut out, stack.len(), &rest[..end].split_whitespace().collect::<Vec<_>>().join(" "));
            i += end;
            continue;
        }
        if let Some(after) = rest.strip_prefix("</")
            && after.starts_with(|c: char| c.is_ascii_alphabetic())
        {
            flush(&mut out, &mut text, stack.len());
            let end = rest.find('>').map_or(rest.len(), |n| n + 1);
            let name = after[..end.saturating_sub(3).min(after.len())]
                .split(|c: char| c.is_whitespace() || c == '>')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(pos) = stack.iter().rposition(|t| *t == name) {
                stack.truncate(pos);
            }
            line(&mut out, stack.len(), &format!("</{name}>"));
            i += end;
            continue;
        }
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            text.push('<');
            i += 1;
            continue;
        }
        flush(&mut out, &mut text, stack.len());
        let (tag, consumed) = parse_start_tag(rest);
        i += consumed;
        line(&mut out, stack.len(), &tag.render());
        if tag.self_closing || VOID.contains(&tag.name.as_str()) {
            continue;
        }
        if RAW.contains(&tag.name.as_str()) {
            let close = format!("</{}", tag.name);
            let end = find_ignore_case(&html[i..], &close).map_or(bytes.len(), |n| i + n);
            let content = &html[i..end];
            if tag.name == "pre" || tag.name == "textarea" {
                if !content.is_empty() {
                    out.push_str(content);
                    if !content.ends_with('\n') {
                        out.push('\n');
                    }
                }
            } else {
                for l in content.lines().map(str::trim).filter(|l| !l.is_empty()) {
                    line(&mut out, stack.len() + 1, l);
                }
            }
            i = end;
            if i < bytes.len() {
                let gt = html[i..].find('>').map_or(bytes.len(), |n| i + n + 1);
                line(&mut out, stack.len(), &format!("</{}>", tag.name));
                i = gt;
            }
            continue;
        }
        if stack.len() < MAX_DEPTH {
            stack.push(tag.name);
        }
    }
    flush(&mut out, &mut text, stack.len());
    out
}

struct StartTag {
    name: String,
    attrs: Vec<(String, Option<String>)>,
    self_closing: bool,
}

impl StartTag {
    fn render(&self) -> String {
        let mut s = format!("<{}", self.name);
        for (k, v) in &self.attrs {
            match v {
                Some(v) => {
                    let v = if k == "class" || k == "style" {
                        v.split_whitespace().collect::<Vec<_>>().join(" ")
                    } else {
                        v.clone()
                    };
                    let _ = write!(s, " {k}=\"{}\"", v.replace('"', "&quot;"));
                }
                None => {
                    let _ = write!(s, " {k}");
                }
            }
        }
        s.push_str(if self.self_closing { " />" } else { ">" });
        s
    }
}

/// Parse `<name attr="v" ...>` from the start of `s`; returns the tag and the bytes consumed.
fn parse_start_tag(s: &str) -> (StartTag, usize) {
    let b = s.as_bytes();
    let mut i = 1;
    let start = i;
    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
        i += 1;
    }
    let name = s[start..i].to_ascii_lowercase();
    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        if b[i] == b'>' {
            i += 1;
            break;
        }
        if b[i] == b'/' {
            i += 1;
            if b.get(i) == Some(&b'>') {
                self_closing = true;
                i += 1;
                break;
            }
            continue;
        }
        let ks = i;
        while i < b.len()
            && !b[i].is_ascii_whitespace()
            && !matches!(b[i], b'=' | b'>')
            && !(b[i] == b'/' && b.get(i + 1) == Some(&b'>'))
        {
            i += 1;
        }
        let key = s[ks..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q @ (b'"' | b'\'')) => {
                    let vs = i + 1;
                    let ve = s[vs..].find(q as char).map_or(b.len(), |n| vs + n);
                    i = (ve + 1).min(b.len());
                    Some(s[vs..ve].to_string())
                }
                _ => {
                    let vs = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    Some(s[vs..i].to_string())
                }
            }
        } else {
            None
        };
        if !key.is_empty() {
            attrs.push((key, value));
        }
    }
    attrs.sort_by(|a, b| a.0.cmp(&b.0));
    (StartTag { name, attrs, self_closing }, i)
}

// ---------------------------------------------------------------------------------------------------------------
// Diffs

/// A unified diff (`@@ -1,3 +1,3 @@` hunks) with `context` lines around each change; empty when the texts match.
pub fn unified(base: &str, head: &str, context: usize) -> String {
    if base == head {
        return String::new();
    }
    similar::TextDiff::from_lines(base, head).unified_diff().context_radius(context).header("base", "head").to_string()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn deeply_nested_html_normalizes_in_linear_space() {
        let html = "<b>".repeat(20_000);
        let out = normalize_html(&html);
        assert!(out.len() < 20_000 * (2 * MAX_INDENT + 8), "{} bytes", out.len());
        // Many raw tags don't each copy the rest of the document.
        let scripts = "<script>x</script>".repeat(20_000);
        let start = std::time::Instant::now();
        let out = normalize_html(&scripts);
        assert_eq!(out.lines().count(), 60_000);
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
        assert!(normalize_html("<SCRIPT>a</SCRIPT>").contains("</script>"), "raw tags still close in any case");
    }

    fn rules(paths: &[&str], patterns: &[&str]) -> CompiledRules {
        IgnoreRules {
            json_paths: paths.iter().map(|s| (*s).to_string()).collect(),
            text_patterns: patterns.iter().map(|s| (*s).to_string()).collect(),
        }
        .compile()
        .unwrap()
    }

    #[test]
    fn detects_formats() {
        assert_eq!(Format::detect(Some("json"), Some("text/plain"), Some("a.html")), Format::Json);
        assert_eq!(Format::detect(None, Some("application/json; charset=utf-8"), None), Format::Json);
        assert_eq!(Format::detect(None, Some("application/vnd.api+json"), None), Format::Json);
        assert_eq!(Format::detect(None, None, Some("page.HTML")), Format::Html);
        assert_eq!(Format::detect(None, Some("text/plain"), Some("x.json")), Format::Json);
        assert_eq!(Format::detect(None, None, Some("button.snap")), Format::Text);
        assert_eq!(Format::detect(Some("bogus"), None, None), Format::Text);
    }

    #[test]
    fn json_key_order_and_spacing_dont_matter() {
        let r = CompiledRules::default();
        let a = normalize(Format::Json, r#"{"b":1,"a":{"y":[1,2],"x":null}}"#, &r);
        let b = normalize(Format::Json, "{\n  \"a\": {\"x\": null, \"y\": [1, 2]},\n  \"b\": 1\n}", &r);
        assert_eq!(a, b);
        assert_eq!(
            a.text,
            "{\n  \"a\": {\n    \"x\": null,\n    \"y\": [\n      1,\n      2\n    ]\n  },\n  \"b\": 1\n}\n"
        );
    }

    #[test]
    fn invalid_json_falls_back_to_text() {
        let n = normalize(Format::Json, "{not json", &CompiledRules::default());
        assert_eq!(n.format, Format::Text);
        assert_eq!(n.text, "{not json");
        assert!(n.note.unwrap().contains("not valid JSON"));
    }

    #[test]
    fn json_paths_ignore_values() {
        let r = rules(&["$.generated_at", "items[*].id", "$..token", "$[\"odd key\"]"], &[]);
        let n = normalize(
            Format::Json,
            r#"{"generated_at":"2026-11-30","odd key":1,"items":[{"id":1,"p":2},{"id":2}],"deep":{"x":{"token":"t"}}}"#,
            &r,
        );
        let v: Value = serde_json::from_str(&n.text).unwrap();
        assert_eq!(
            v,
            json!({"generated_at":"[ignored]","odd key":"[ignored]","items":[{"id":"[ignored]","p":2},{"id":"[ignored]"}],"deep":{"x":{"token":"[ignored]"}}})
        );
    }

    #[test]
    fn rejects_bad_rules() {
        assert!(IgnoreRules { json_paths: vec!["$.a[".into()], ..Default::default() }.compile().is_err());
        assert!(IgnoreRules { json_paths: vec!["$".into()], ..Default::default() }.compile().is_err());
        assert!(IgnoreRules { text_patterns: vec!["(".into()], ..Default::default() }.compile().is_err());
        assert!(IgnoreRules { text_patterns: vec!["".into()], ..Default::default() }.compile().is_err());
        assert!(serde_json::from_str::<IgnoreRules>(r#"{"paths": ["$.a"]}"#).is_err());
        assert!(JsonPath::parse("$.a[0]['b c'].*..d").is_ok());
    }

    #[test]
    fn text_patterns_apply_to_every_format() {
        let r = rules(&[], &[r"\d{4}-\d{2}-\d{2}"]);
        assert_eq!(normalize(Format::Text, "on 2026-11-30\r\n", &r).text, "on [ignored]\n");
        assert_eq!(normalize(Format::Json, r#"{"d":"2026-11-30"}"#, &r).text, "{\n  \"d\": \"[ignored]\"\n}\n");
    }

    #[test]
    fn json_changes_by_path() {
        let base = json!({"items":[{"price":10},{"price":5}],"note":"x","total":15});
        let head = json!({"items":[{"price":12},{"price":5},{"price":1}],"total":18,"currency":"USD"});
        let (changes, more) = json_changes(&base, &head, 50);
        assert!(!more);
        let lines: Vec<String> = changes.iter().map(PathChange::line).collect();
        assert_eq!(
            lines,
            vec![
                "currency: added \"USD\"",
                "items[0].price: 10 → 12",
                "items[2]: added {\"price\":1}",
                "note: removed \"x\"",
                "total: 15 → 18",
            ]
        );
    }

    #[test]
    fn json_changes_align_inserted_elements_and_stop_at_the_limit() {
        let base = json!([1, 2, 3, 4]);
        let head = json!([0, 1, 2, 3, 4]);
        let (changes, _) = json_changes(&base, &head, 10);
        assert_eq!(changes.iter().map(PathChange::line).collect::<Vec<_>>(), vec!["[0]: added 0"]);
        let (changes, more) = json_changes(&json!({"a":1,"b":1,"c":1}), &json!({"a":2,"b":2,"c":2}), 2);
        assert_eq!(changes.len(), 2);
        assert!(more);
        let (changes, _) = json_changes(&json!({"a b": 1}), &json!(3), 10);
        assert_eq!(changes[0].path, "$");
        let (changes, _) = json_changes(&json!({"a b": 1}), &json!({"a b": 2}), 10);
        assert_eq!(changes[0].path, "[\"a b\"]");
    }

    #[test]
    fn html_attribute_order_and_whitespace_dont_matter() {
        let a = normalize_html("<div class=\"a  b\" id=x><p>Hello\n   world</p><br><img src='i.png' alt=\"\"/></div>");
        let b = normalize_html(
            "<DIV id=\"x\"   class=\"a b\">\n  <p>Hello world</p>\n  <br>\n  <img alt=\"\" src=\"i.png\" />\n</DIV>",
        );
        assert_eq!(a, b);
        assert_eq!(
            a,
            "<div class=\"a b\" id=\"x\">\n  <p>\n    Hello world\n  </p>\n  <br>\n  <img alt=\"\" src=\"i.png\" />\n</div>\n"
        );
    }

    #[test]
    fn html_keeps_raw_text_and_survives_bad_markup() {
        let n = normalize_html(
            "<!DOCTYPE html><pre>  a\n    b</pre><script>\n  if (a < b) { x() }\n</script><p>1 < 2</p></span>",
        );
        assert_eq!(
            n,
            "<!DOCTYPE html>\n<pre>\n  a\n    b\n</pre>\n<script>\n  if (a < b) { x() }\n</script>\n<p>\n  1 < 2\n</p>\n</span>\n"
        );
        assert_eq!(normalize_html("<!-- a\n  b --><b"), "<!-- a b -->\n<b>\n");
    }

    #[test]
    fn unified_diff_has_hunks() {
        let d = unified("a\nb\nc\n", "a\nB\nc\n", 1);
        assert!(d.contains("@@ -1,3 +1,3 @@"), "{d}");
        assert!(d.contains("-b\n+B\n"), "{d}");
        assert_eq!(unified("x", "x", 3), "");
    }
}
