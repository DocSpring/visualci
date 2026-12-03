#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

/// `#[derive(Settings)]`: the struct's fields are settings, each read from one environment variable.
///
/// On a field:
///
/// - `#[env("NAME")]` on an `Option<T>` field: optional, `None` when unset.
/// - `#[env("NAME", default = "...")]`: the default when unset. A string, number or boolean literal, parsed like the
///   variable's value and shown as-is in the docs.
/// - `#[env("NAME", required)]`: loading fails when it's unset.
/// - `required_in_production` (on an `Option<T>` field): loading fails when it's unset and the loader is in
///   production mode.
/// - `secret`: masked in `Debug` output and [`Summary`].
/// - `example = "..."`: an example value for the docs and `.env.example`.
/// - `#[settings(nested)]`, instead of `#[env]`: another `Settings` struct, whose settings are its own group.
///
/// Every `#[env]` field needs a doc comment: it's the setting's description in the docs. On the struct,
/// `#[settings(title = "...")]` titles the group in the docs (the struct's name otherwise), and the struct's doc
/// comment introduces it. The derive also implements `Debug`, with secrets masked, so don't derive `Debug` as well.
pub use envschema_derive::Settings;

/// Where variables are read from.
pub trait Source {
    /// The variable's value, or `None` when it's unset. An empty value counts as unset.
    fn get(&self, name: &str) -> Option<String>;
}

/// The process's environment.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessEnv;

impl Source for ProcessEnv {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

impl<F: Fn(&str) -> Option<String>> Source for F {
    fn get(&self, name: &str) -> Option<String> {
        self(name)
    }
}

impl Source for HashMap<String, String> {
    fn get(&self, name: &str) -> Option<String> {
        HashMap::get(self, name).cloned()
    }
}

impl Source for BTreeMap<String, String> {
    fn get(&self, name: &str) -> Option<String> {
        BTreeMap::get(self, name).cloned()
    }
}

/// Pairs, as tests write them. A name given twice reads its last value.
impl<const N: usize> Source for [(&str, &str); N] {
    fn get(&self, name: &str) -> Option<String> {
        self.iter().rev().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_string())
    }
}

impl Source for Vec<(&str, &str)> {
    fn get(&self, name: &str) -> Option<String> {
        self.iter().rev().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_string())
    }
}

/// A setting's type: how a variable's text becomes a value, and back for the logs.
///
/// Implemented for `String`, `bool`, the integers, `f64` and comma-separated `Vec<T>`. A type of your own:
///
/// ```
/// use envschema::{Settings, Value};
///
/// #[derive(Debug, Default, PartialEq)]
/// enum LogFormat {
///     #[default]
///     Text,
///     Json,
/// }
///
/// impl Value for LogFormat {
///     const KIND: &'static str = "`text` or `json`";
///
///     fn parse(raw: &str) -> Result<Self, String> {
///         match raw {
///             "text" => Ok(Self::Text),
///             "json" => Ok(Self::Json),
///             _ => Err("expected text or json".to_string()),
///         }
///     }
///
///     fn show(&self) -> String {
///         match self {
///             Self::Text => "text".to_string(),
///             Self::Json => "json".to_string(),
///         }
///     }
/// }
///
/// #[derive(Settings)]
/// struct Logging {
///     /// How log lines are written.
///     #[env("MYAPP_LOG_FORMAT", default = "text")]
///     format: LogFormat,
/// }
///
/// assert_eq!(Logging::load(&[("MYAPP_LOG_FORMAT", "json")], false).unwrap().format, LogFormat::Json);
/// assert!(Logging::load(&[("MYAPP_LOG_FORMAT", "xml")], false).is_err());
/// ```
pub trait Value: Sized {
    /// The type's name in the docs, such as `string` or `integer`.
    const KIND: &'static str;

    /// Parse a variable's (non-empty) value.
    ///
    /// # Errors
    /// Why the text isn't a valid value, such as "expected a whole number".
    fn parse(raw: &str) -> Result<Self, String>;

    /// The value as a variable would hold it.
    fn show(&self) -> String;
}

impl Value for String {
    const KIND: &'static str = "string";

    fn parse(raw: &str) -> Result<Self, String> {
        Ok(raw.to_string())
    }

    fn show(&self) -> String {
        self.clone()
    }
}

/// `true`, `1`, `yes` and `on` are true; `false`, `0`, `no` and `off` are false, in any case.
impl Value for bool {
    const KIND: &'static str = "boolean";

    fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(true),
            "false" | "0" | "no" | "off" => Ok(false),
            _ => Err("expected true or false (or 1/0, yes/no, on/off)".to_string()),
        }
    }

    fn show(&self) -> String {
        self.to_string()
    }
}

macro_rules! integers {
    ($($t:ty),*) => {$(
        impl Value for $t {
            const KIND: &'static str = "integer";

            fn parse(raw: &str) -> Result<Self, String> {
                raw.trim().replace('_', "").parse().map_err(|e| format!("expected a whole number ({e})"))
            }

            fn show(&self) -> String {
                self.to_string()
            }
        }
    )*};
}
integers!(i16, i32, i64, u8, u16, u32, u64, usize);

impl Value for f64 {
    const KIND: &'static str = "number";

    fn parse(raw: &str) -> Result<Self, String> {
        raw.trim().parse().map_err(|e| format!("expected a number ({e})"))
    }

    fn show(&self) -> String {
        self.to_string()
    }
}

/// A comma-separated list. Items are trimmed, and empty ones dropped.
impl<T: Value> Value for Vec<T> {
    const KIND: &'static str = "comma-separated list";

    fn parse(raw: &str) -> Result<Self, String> {
        raw.split(',').map(str::trim).filter(|item| !item.is_empty()).map(T::parse).collect()
    }

    fn show(&self) -> String {
        self.iter().map(Value::show).collect::<Vec<_>>().join(",")
    }
}

/// One setting, as the schema describes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Variable {
    /// The environment variable's name, such as `MYAPP_PORT`.
    pub name: &'static str,
    /// What it's for: the field's doc comment, for the docs.
    pub description: &'static str,
    /// The type's name ([`Value::KIND`]).
    pub kind: &'static str,
    /// The default when it's unset, as written in the attribute.
    pub default: Option<&'static str>,
    /// An example value for the docs and `.env.example`.
    pub example: Option<&'static str>,
    /// Loading fails when it's unset.
    pub required: bool,
    /// Loading in production mode fails when it's unset.
    pub required_in_production: bool,
    /// Its value is masked in `Debug` output, [`Summary`] and error messages.
    pub secret: bool,
}

impl Variable {
    /// A string variable read by something else (a framework, a library), described for the docs. Set the rest with
    /// the builder methods.
    #[must_use]
    pub const fn new(name: &'static str, description: &'static str) -> Self {
        Self {
            name,
            description,
            kind: "string",
            default: None,
            example: None,
            required: false,
            required_in_production: false,
            secret: false,
        }
    }

    /// The type's name in the docs, such as `integer` (`string` otherwise).
    #[must_use]
    pub const fn kind(mut self, kind: &'static str) -> Self {
        self.kind = kind;
        self
    }

    /// The value the reader uses when it's unset.
    #[must_use]
    pub const fn default(mut self, default: &'static str) -> Self {
        self.default = Some(default);
        self
    }

    /// An example value for the docs and `.env.example`.
    #[must_use]
    pub const fn example(mut self, example: &'static str) -> Self {
        self.example = Some(example);
        self
    }

    /// The reader fails without it.
    #[must_use]
    pub const fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// Production needs it: [`Schema::missing_in_production`] reports it when it's unset.
    #[must_use]
    pub const fn required_in_production(mut self) -> Self {
        self.required_in_production = true;
        self
    }

    /// Its value is a secret.
    #[must_use]
    pub const fn secret(mut self) -> Self {
        self.secret = true;
        self
    }
}

/// The settings of one struct, or variables something else reads ([`Group::external`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    /// The group's heading in the docs.
    pub title: &'static str,
    /// The paragraph under the heading: the struct's doc comment.
    pub description: &'static str,
    /// Its variables, in the struct's order.
    pub variables: Vec<Variable>,
    /// Read by something else (a framework, a library, the test suite), and described here so the docs and the
    /// unknown-variable check cover them too.
    pub external: bool,
}

impl Group {
    /// Variables something else reads, described alongside the app's own.
    #[must_use]
    pub fn external(title: &'static str, description: &'static str, variables: &[Variable]) -> Self {
        Self { title, description, variables: variables.to_vec(), external: true }
    }
}

/// Every group of settings, in order: what the docs list, and what the unknown-variable check knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Schema {
    /// The groups, in the docs' order: the struct's own and its nested structs', then the external ones.
    pub groups: Vec<Group>,
    /// Names with the prefix that belong to other programs (a CLI sharing the prefix), so they're never unknown. Not
    /// in the docs.
    pub ignored: Vec<&'static str>,
}

/// A variable with the prefix that nothing reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unknown {
    /// The variable's name.
    pub name: String,
    /// The known variable whose name is closest.
    pub closest: Option<&'static str>,
}

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is set, but nothing reads it", self.name)?;
        if let Some(closest) = self.closest {
            write!(f, " (did you mean {closest}?)")?;
        }
        Ok(())
    }
}

impl Schema {
    /// Add variables something else reads, after the struct's own groups.
    #[must_use]
    pub fn with_group(mut self, group: Group) -> Self {
        self.groups.push(group);
        self
    }

    /// Names with the prefix that other programs read.
    #[must_use]
    pub fn ignoring(mut self, names: &[&'static str]) -> Self {
        self.ignored.extend_from_slice(names);
        self
    }

    /// Every variable, in the docs' order.
    pub fn variables(&self) -> impl Iterator<Item = &Variable> {
        self.groups.iter().flat_map(|group| group.variables.iter())
    }

    /// Mistakes in the schema itself: a name used twice, or one of the struct's own settings without the prefix.
    /// Worth a unit test.
    #[must_use]
    pub fn mistakes(&self, prefix: &str) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut mistakes = Vec::new();
        for group in &self.groups {
            for variable in &group.variables {
                if !seen.insert(variable.name) {
                    mistakes.push(format!("{} is described twice", variable.name));
                }
                if !group.external && !variable.name.starts_with(prefix) {
                    mistakes.push(format!("{} ({}) doesn't start with {prefix}", variable.name, group.title));
                }
                if self.ignored.contains(&variable.name) {
                    mistakes.push(format!("{} is both a setting and ignored as another program's", variable.name));
                }
            }
        }
        mistakes
    }

    /// The variables in `names` that start with `prefix` but that the schema doesn't know (described nowhere, and
    /// not ignored), each with the known variable whose name is closest.
    pub fn unknown<'a>(&self, prefix: &str, names: impl IntoIterator<Item = &'a str>) -> Vec<Unknown> {
        let known: Vec<&'static str> = self.variables().map(|v| v.name).collect();
        let mut unknown: Vec<Unknown> = names
            .into_iter()
            .filter(|name| name.starts_with(prefix) && !known.contains(name) && !self.ignored.contains(name))
            .map(|name| Unknown { name: name.to_string(), closest: closest(name, &known) })
            .collect();
        unknown.sort_by(|a, b| a.name.cmp(&b.name));
        unknown.dedup();
        unknown
    }

    /// The external variables production needs that `source` doesn't set. The struct's own are checked as it loads.
    #[must_use]
    pub fn missing_in_production(&self, source: &dyn Source) -> Vec<Problem> {
        self.groups
            .iter()
            .filter(|group| group.external)
            .flat_map(|group| group.variables.iter())
            .filter(|v| v.required_in_production && present(source, v.name).is_none())
            .map(|v| Problem::missing_in_production(v.name))
            .collect()
    }

    /// The reference docs: a section per group with a table of its variables.
    #[must_use]
    pub fn markdown(&self) -> String {
        let mut out = String::new();
        for group in &self.groups {
            out.push_str(&format!("## {}\n\n", group.title));
            if !group.description.is_empty() {
                out.push_str(group.description);
                out.push_str("\n\n");
            }
            out.push_str("| Variable | Type | Default | Description |\n| --- | --- | --- | --- |\n");
            for v in &group.variables {
                let default =
                    v.default.map_or_else(String::new, |d| if d.is_empty() { "(empty)".into() } else { code(d) });
                out.push_str(&format!(
                    "| {} | {} | {} | {} |\n",
                    code(v.name),
                    v.kind,
                    cell(&default),
                    cell(&describe(v)),
                ));
            }
            out.push('\n');
        }
        out.truncate(out.trim_end().len());
        out.push('\n');
        out
    }

    /// A `.env.example`: every variable with its description, the required ones to fill in, the rest commented out
    /// with their defaults.
    #[must_use]
    pub fn dotenv_example(&self) -> String {
        let mut out = String::new();
        for group in &self.groups {
            let rule = "#".repeat(118);
            out.push_str(&format!("{rule}\n# {}\n{rule}\n\n", group.title));
            for v in &group.variables {
                for line in wrap(&describe(v).replace("**", "").replace('`', ""), 116) {
                    out.push_str(&format!("# {line}\n"));
                }
                let value = v.example.or(v.default).unwrap_or("");
                if v.required || v.required_in_production {
                    out.push_str(&format!("{}={}\n\n", v.name, quote_env(value)));
                } else {
                    out.push_str(&format!("# {}={}\n\n", v.name, quote_env(value)));
                }
            }
        }
        out.truncate(out.trim_end().len());
        out.push('\n');
        out
    }
}

/// A variable's description with what the docs say first: required, required in production, secret, an example.
fn describe(v: &Variable) -> String {
    let mut notes = Vec::new();
    if v.required {
        notes.push("**Required.**".to_string());
    } else if v.required_in_production {
        notes.push("**Required in production.**".to_string());
    }
    if v.secret {
        notes.push("Secret.".to_string());
    }
    notes.push(v.description.replace("\n\n", " "));
    if let Some(example) = v.example {
        notes.push(format!("Example: {}.", code(example)));
    }
    notes.join(" ")
}

fn code(text: &str) -> String {
    if text.contains('`') { format!("`` {text} ``") } else { format!("`{text}`") }
}

/// Text for a Markdown table cell.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

/// A value for a `.env` line, quoted when it has spaces or quotes.
fn quote_env(value: &str) -> String {
    if value.chars().any(|c| c.is_whitespace() || c == '"' || c == '#' || c == '\'') {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The known name closest to `name` by edit distance.
fn closest(name: &str, known: &[&'static str]) -> Option<&'static str> {
    known.iter().copied().min_by_key(|candidate| distance(name, candidate))
}

/// Levenshtein distance, by characters.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut current = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(ca != *cb);
            current[j + 1] = substitution.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        previous = current;
    }
    previous[b.len()]
}

fn present(source: &dyn Source, name: &str) -> Option<String> {
    source.get(name).filter(|value| !value.is_empty())
}

/// Something wrong with one variable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The variable it's about.
    pub variable: &'static str,
    /// What's wrong, naming the variable, such as "MYAPP_SECRET_KEY is required, but isn't set".
    pub message: String,
}

impl Problem {
    fn missing_in_production(variable: &'static str) -> Self {
        Self { variable, message: format!("{variable} is required in production, but isn't set") }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Every problem found while loading, one per line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problems(
    /// The problems, in the schema's order.
    pub Vec<Problem>,
);

impl fmt::Display for Problems {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the environment is invalid:")?;
        for problem in &self.0 {
            write!(f, "\n  - {problem}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Problems {}

/// Reads settings from a [`Source`], noting every problem instead of stopping at the first. The derived
/// [`Settings::read`] calls it.
pub struct Loader<'a> {
    source: &'a dyn Source,
    production: bool,
    problems: Vec<Problem>,
}

impl<'a> Loader<'a> {
    /// A loader for `source`, not in production mode.
    #[must_use]
    pub fn new(source: &'a dyn Source) -> Self {
        Self { source, production: false, problems: Vec::new() }
    }

    /// In production, `required_in_production` settings are required.
    #[must_use]
    pub fn production(mut self, production: bool) -> Self {
        self.production = production;
        self
    }

    /// The problems found so far.
    #[must_use]
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// Every problem found.
    #[must_use]
    pub fn into_problems(self) -> Vec<Problem> {
        self.problems
    }

    fn parse<T: Value>(&mut self, variable: &Variable, raw: &str) -> Option<T> {
        match T::parse(raw) {
            Ok(value) => Some(value),
            Err(error) => {
                let shown = if variable.secret { "a value".to_string() } else { format!("`{raw}`") };
                self.problems.push(Problem {
                    variable: variable.name,
                    message: format!("{} is set to {shown}, which is invalid: {error}", variable.name),
                });
                None
            }
        }
    }

    /// An `Option` setting.
    pub fn optional<T: Value>(&mut self, variable: &Variable) -> Option<T> {
        match present(self.source, variable.name) {
            Some(raw) => self.parse(variable, &raw),
            None => {
                if self.production && variable.required_in_production {
                    self.problems.push(Problem::missing_in_production(variable.name));
                }
                None
            }
        }
    }

    /// A setting with a default. An invalid value is a problem, and the default stands in for it.
    pub fn defaulted<T: Value + Default>(&mut self, variable: &Variable) -> T {
        if let Some(raw) = present(self.source, variable.name)
            && let Some(value) = self.parse(variable, &raw)
        {
            return value;
        }
        let default = variable.default.unwrap_or("");
        if default.is_empty() {
            return T::parse(default).unwrap_or_default();
        }
        match T::parse(default) {
            Ok(value) => value,
            Err(error) => {
                self.problems.push(Problem {
                    variable: variable.name,
                    message: format!("{}'s default `{default}` is invalid: {error}", variable.name),
                });
                T::default()
            }
        }
    }

    /// A required setting. Missing or invalid is a problem, and `T::default()` stands in for it.
    pub fn required<T: Value + Default>(&mut self, variable: &Variable) -> T {
        match present(self.source, variable.name) {
            Some(raw) => self.parse(variable, &raw).unwrap_or_default(),
            None => {
                self.problems.push(Problem {
                    variable: variable.name,
                    message: format!("{} is required, but isn't set", variable.name),
                });
                T::default()
            }
        }
    }
}

/// A struct of settings. Derive it with `#[derive(Settings)]`.
pub trait Settings: Sized {
    /// Push this struct's group of settings, then its nested structs' groups.
    fn groups(out: &mut Vec<Group>);

    /// Read every setting, noting problems in `loader`.
    fn read(loader: &mut Loader<'_>) -> Self;

    /// Push each setting's name and value, secrets masked.
    fn describe(&self, out: &mut Vec<Shown>);

    /// The schema: every group, in order.
    #[must_use]
    fn schema() -> Schema {
        let mut groups = Vec::new();
        Self::groups(&mut groups);
        Schema { groups, ignored: Vec::new() }
    }

    /// Read the settings from `source`, with what `loader` found wrong. Missing and invalid settings get their
    /// defaults (or the type's), so the app can still say everything that's wrong at once.
    #[must_use]
    fn load_reporting(source: &dyn Source, production: bool) -> (Self, Vec<Problem>) {
        let mut loader = Loader::new(source).production(production);
        let settings = Self::read(&mut loader);
        (settings, loader.into_problems())
    }

    /// Read the settings from `source`.
    ///
    /// # Errors
    /// Every missing or invalid setting, at once.
    fn load(source: &dyn Source, production: bool) -> Result<Self, Problems> {
        let (settings, problems) = Self::load_reporting(source, production);
        if problems.is_empty() { Ok(settings) } else { Err(Problems(problems)) }
    }

    /// The settings that are set, secrets masked: for a log line at boot.
    #[must_use]
    fn summary(&self) -> Summary {
        let mut shown = Vec::new();
        self.describe(&mut shown);
        Summary(shown)
    }
}

/// A setting's name and value for logs, a secret's value masked.
#[derive(Clone, PartialEq, Eq)]
pub struct Shown {
    /// The variable's name.
    pub name: &'static str,
    /// `None` when unset; `<redacted>` for a secret that's set.
    pub value: Option<String>,
}

impl Shown {
    /// A setting's name and value, masked when it's a secret. An empty value is unset.
    #[must_use]
    pub fn new(name: &'static str, secret: bool, value: Option<String>) -> Self {
        let value = value.filter(|v| !v.is_empty()).map(|v| if secret { Redacted.to_string() } else { v });
        Self { name, value }
    }
}

impl fmt::Debug for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.value {
            Some(value) => write!(f, "{}={value}", self.name),
            None => write!(f, "{} unset", self.name),
        }
    }
}

/// The settings that are set, as `NAME=value` pairs separated by spaces, secrets masked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary(
    /// Every setting, set or not, in the schema's order.
    pub Vec<Shown>,
);

impl fmt::Display for Summary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for shown in &self.0 {
            let Some(value) = &shown.value else { continue };
            if !first {
                f.write_str(" ")?;
            }
            first = false;
            if value.chars().any(char::is_whitespace) {
                write!(f, "{}={value:?}", shown.name)?;
            } else {
                write!(f, "{}={value}", shown.name)?;
            }
        }
        Ok(())
    }
}

/// What `Debug` and [`Summary`] show for a secret that's set.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Redacted;

impl fmt::Debug for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl fmt::Display for Redacted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_counts_edits() {
        assert_eq!(distance("kitten", "sitting"), 3);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("same", "same"), 0);
    }

    #[test]
    fn wrapping_keeps_words_whole() {
        assert_eq!(wrap("one two three four", 9), vec!["one two", "three", "four"]);
    }

    #[test]
    fn env_values_are_quoted_only_when_they_need_it() {
        assert_eq!(quote_env("auto"), "auto");
        assert_eq!(quote_env("VisualCI <support@visualci.com>"), "\"VisualCI <support@visualci.com>\"");
    }

    #[test]
    fn booleans_and_lists_parse_like_the_docs_say() {
        assert_eq!(bool::parse("Yes"), Ok(true));
        assert_eq!(bool::parse("off"), Ok(false));
        assert!(bool::parse("maybe").is_err());
        assert_eq!(Vec::<String>::parse(" a, b ,,c"), Ok(vec!["a".into(), "b".into(), "c".into()]));
        assert_eq!(i64::parse("50_000"), Ok(50_000));
    }
}
