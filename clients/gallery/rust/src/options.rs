//! The gallery's options (contract/SPEC.md, "Options"): their validation, their canonical JSON for the Version switch,
//! and the dimensions they resolve to. Split from model.rs, whose private helpers it shares.

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::*;
/// The options' names, in the contract's order: what the Version switch carries to the browser.
const OPTION_KEYS: [&str; 24] = [
    "title",
    "headingLevel",
    "id",
    "dimensions",
    "screens",
    "order",
    "groups",
    "groupOrder",
    "credit",
    "layout",
    "themeSwitch",
    "seeAll",
    "preload",
    "deepLinks",
    "text",
    "search",
    "zoom",
    "wrap",
    "transition",
    "transitionDuration",
    "newBadges",
    "versions",
    "tabPaths",
    "group",
];

/// A JSON string as the contract writes it: `"`, `\` and U+0000 to U+001F escaped, nothing else.
fn canonical_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// JSON with every object's keys sorted by code point and no white space: the same bytes in every language.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => out.push_str(&i.to_string()),
            (_, Some(u), _) => out.push_str(&u.to_string()),
            // Every number an option takes is whole: 3.0 is 3, as in JavaScript.
            // -0.0 matches too: JSON.stringify(-0) is "0".
            (_, _, Some(0.0)) => out.push('0'),
            (_, _, Some(f)) => out.push_str(&f.to_string()),
            _ => out.push_str(&n.to_string()),
        },
        Value::String(s) => canonical_string(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(v, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            // Rust compares strings by their UTF-8 bytes, which is code point order.
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical_string(k, out);
                out.push(':');
                canonical(&m[k], out);
            }
            out.push('}');
        }
    }
}

/// The options as the Version switch carries them (the model's `versions.options`): those of the contract's table
/// that are set and not null (a null title too), as canonical JSON (contract/SPEC.md, "The model").
pub fn options_json(options: &Options) -> String {
    let set: Map<String, Value> = OPTION_KEYS
        .iter()
        .filter_map(|k| {
            options.raw.get(*k).filter(|v| !v.is_null() || *k == "title").map(|v| (k.to_string(), v.clone()))
        })
        .collect();
    let mut out = String::new();
    canonical(&Value::Object(set), &mut out);
    out
}

/// A JSON object of the pairs whose value isn't null: a setter's `None` leaves its field out, as a site writing the
/// options as JSON would.
fn object(pairs: Vec<(&str, Value)>) -> Value {
    Value::Object(pairs.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.to_string(), v)).collect())
}

/// The options a site can set (contract/SPEC.md, "Input"), as JSON-shaped values so every renderer takes the same
/// ones. Build them with [`Options::default`] and the setters, or [`Options::from_json`].
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub(crate) raw: Map<String, Value>,
}

impl Options {
    /// Options from a JSON object with the contract's names (`headingLevel`, `groupOrder`, `themeSwitch`, `seeAll`).
    pub fn from_json(value: &Value) -> Result<Self, Error> {
        match value {
            Value::Object(m) => Ok(Options { raw: m.clone() }),
            _ => fail("gallery options must be an object"),
        }
    }
    pub(crate) fn set(mut self, key: &str, value: Value) -> Self {
        self.raw.insert(key.to_string(), value);
        self
    }
    /// The gallery's heading and accessible name; `None` keeps the name (text `label`, "Screenshots") but shows no
    /// heading.
    pub fn title(self, title: Option<&str>) -> Self {
        self.set("title", title.map_or(Value::Null, |t| Value::String(t.into())))
    }
    pub fn heading_level(self, level: u8) -> Self {
        self.set("headingLevel", level.into())
    }
    pub fn id(self, id: &str) -> Self {
        self.set("id", id.into())
    }
    /// A screen's title and caption, by key (`ios/usage`, `overview`).
    pub fn screen(mut self, key: &str, title: Option<&str>, caption: Option<&str>) -> Self {
        let screens = self.raw.entry("screens").or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(m) = screens {
            m.insert(key.into(), object(vec![("title", title.into()), ("caption", caption.into())]));
        }
        self
    }
    pub fn order<S: AsRef<str>>(self, keys: &[S]) -> Self {
        self.set("order", keys.iter().map(|k| Value::String(k.as_ref().into())).collect())
    }
    /// A group's title, the size of its shots whose names give none (a value of the `size` dimension: `"desktop"` or
    /// `"phone"` by default), and how its images fit their cards (`"cover"` or `"contain"`).
    pub fn group(mut self, name: &str, title: Option<&str>, size: Option<&str>, fit: Option<&str>) -> Self {
        let groups = self.raw.entry("groups").or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(m) = groups {
            m.insert(name.into(), object(vec![("title", title.into()), ("size", size.into()), ("fit", fit.into())]));
        }
        self
    }
    /// A dimension (contract/SPEC.md, "Dimensions"): `theme` or `size` changes the built-in one, any other key adds
    /// one after them, in the order of the calls. `missing` is `"error"`, `"hide"` or `"first"`; `values` are
    /// `(key, label, below)`, where `below` is only for sizes. `None` or an empty `values` keeps the built-in one's
    /// (a new dimension needs values).
    pub fn dimension(
        mut self,
        key: &str,
        label: Option<&str>,
        missing: Option<&str>,
        values: &[(&str, Option<&str>, Option<u64>)],
    ) -> Self {
        let mut entry = object(vec![("key", key.into()), ("label", label.into()), ("missing", missing.into())]);
        if !values.is_empty() {
            entry["values"] = values
                .iter()
                .map(|(k, label, below)| {
                    object(vec![("key", (*k).into()), ("label", (*label).into()), ("below", (*below).into())])
                })
                .collect();
        }
        let list = self.raw.entry("dimensions").or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(a) = list {
            a.push(entry);
        }
        self
    }
    pub fn group_order<S: AsRef<str>>(self, names: &[S]) -> Self {
        self.set("groupOrder", names.iter().map(|k| Value::String(k.as_ref().into())).collect())
    }
    pub fn credit(self, on: bool) -> Self {
        self.set("credit", on.into())
    }
    /// `"grid"` (tabs per group) or `"strip"` (one row that scrolls sideways).
    pub fn layout(self, layout: &str) -> Self {
        self.set("layout", layout.into())
    }
    pub fn theme_switch(self, on: bool) -> Self {
        self.set("themeSwitch", on.into())
    }
    pub fn see_all(self, href: &str, text: Option<&str>) -> Self {
        self.set("seeAll", object(vec![("href", href.into()), ("text", text.into())]))
    }
    /// Predictive preloading of the images a reader is likely to look at next: on by default, `false` turns it off.
    pub fn preload(self, on: bool) -> Self {
        self.set("preload", on.into())
    }
    /// Preloading with caps of the site's own: `fold` above-the-fold thumbnails always load, past them at most `count`
    /// images and `bytes` bytes, `parallel` requests at once (1 to 8). `None` keeps a cap's default (250, 500,
    /// 50000000, 4).
    pub fn preload_caps(
        self,
        fold: Option<u64>,
        count: Option<u64>,
        bytes: Option<u64>,
        parallel: Option<u64>,
    ) -> Self {
        self.set(
            "preload",
            object(vec![
                ("fold", fold.into()),
                ("count", count.into()),
                ("bytes", bytes.into()),
                ("parallel", parallel.into()),
            ]),
        )
    }
    /// The URL's hash names the shown tab, the open screen and the values chosen, so a link opens them (`#iphone`).
    /// On by default; `false` leaves the page's URL alone.
    pub fn deep_links(self, on: bool) -> Self {
        self.set("deepLinks", on.into())
    }
    /// Path mode (contract/SPEC.md, "Tab URLs"): each tab links to `{base}/{slug}` (`"/screenshots"` gives
    /// `/screenshots/iphone`), a page of its own, and the script switches tabs in place.
    pub fn tab_paths(self, base: &str) -> Self {
        self.set("tabPaths", base.into())
    }
    /// The group whose tab shows when the page loads, by name: in path mode, the group of the page being built.
    pub fn shown_group(self, name: &str) -> Self {
        self.set("group", name.into())
    }
    /// In path mode, the page's `<title>` and meta description while a group's tab shows, beside its other options.
    pub fn group_page(mut self, name: &str, page_title: Option<&str>, description: Option<&str>) -> Self {
        let groups = self.raw.entry("groups").or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(m) = groups {
            if let Value::Object(entry) = m.entry(name).or_insert_with(|| Value::Object(Map::new())) {
                entry.insert("pageTitle".into(), page_title.into());
                entry.insert("description".into(), description.into());
            }
        }
        self
    }
    /// The grid's search box, which filters the cards by title and caption across tabs: `true` always shows it,
    /// `false` never. By default it shows once the gallery has 40 screens; the strip never has one.
    pub fn search(self, on: bool) -> Self {
        self.set("search", on.into())
    }
    /// The grid's search box, shown once the gallery has this many screens (in every group), from 0 to 1000000.
    pub fn search_from(self, screens: u64) -> Self {
        self.set("search", screens.into())
    }
    /// A New badge on each screen whose picture changed in the last 30 days (`true`); off by default.
    pub fn new_badges(self, on: bool) -> Self {
        self.set("newBadges", on.into())
    }
    /// A New badge on each screen whose picture changed in the last `days` days, from 1 to 3650.
    pub fn new_badges_days(self, days: u64) -> Self {
        self.set("newBadges", days.into())
    }
    /// The Version switch, when the manifest lists versions: Latest and each release the project reported, the grid
    /// only. Off by default.
    pub fn versions(self, on: bool) -> Self {
        self.set("versions", on.into())
    }
    /// One of the gallery's own words, by key (contract/SPEC.md, "Text"): `label`, `open` (`{title}` is the screen's
    /// title), `previous`, `next`, `close`, `back`, `forward`, `credit` (`{link}` is the link to VisualCI), `and`,
    /// `search`, `empty`, `new`, `change` (`{title}` is the screen's title), `version` or `latest`. An unknown key makes
    /// the options invalid.
    pub fn text(mut self, key: &str, value: &str) -> Self {
        let text = self.raw.entry("text").or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(m) = text {
            m.insert(key.into(), value.into());
        }
        self
    }

    /// An option's value, with null meaning absent; `check` false is an error.
    pub(crate) fn get(&self, key: &str, check: impl Fn(&Value) -> bool) -> Result<Option<&Value>, Error> {
        match self.raw.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) if check(v) => Ok(Some(v)),
            Some(_) => fail(format!("gallery option {key} is invalid")),
        }
    }
}

pub(super) fn texts(keys: &'static [&'static str]) -> impl Fn(&Value) -> bool {
    move |v| {
        v.as_object().is_some_and(|m| {
            m.values().all(|entry| {
                entry.as_object().is_some_and(|e| {
                    e.iter().all(|(k, x)| keys.contains(&k.as_str()) && (x.is_null() || x.is_string()))
                })
            })
        })
    }
}

pub(super) fn group_options(sizes: &[DimensionValue]) -> impl Fn(&Value) -> bool {
    move |v| {
        v.as_object().is_some_and(|m| {
            m.values().all(|entry| {
                entry.as_object().is_some_and(|e| {
                    e.iter().all(|(k, x)| match (k.as_str(), x) {
                        ("title" | "size" | "fit" | "pageTitle" | "description", Value::Null) => true,
                        ("title" | "pageTitle" | "description", Value::String(_)) => true,
                        ("size", Value::String(s)) => sizes.iter().any(|v| &v.key == s),
                        ("fit", Value::String(f)) => f == "cover" || f == "contain",
                        _ => false,
                    })
                })
            })
        })
    }
}

/// Path mode's base: a path from the root, with nothing a browser would drop or read as a query or fragment.
pub(super) fn tab_path(value: &str) -> bool {
    value.starts_with('/') && !value.chars().any(|c| c <= ' ' || matches!(c, '\x7f' | '?' | '#' | '\\'))
}

/// Whether the manifest has a group of that name.
pub(super) fn groups_named(manifest: &Value, name: &str) -> bool {
    manifest["groups"].as_array().is_some_and(|gs| gs.iter().any(|g| g["name"].as_str() == Some(name)))
}

/// Absent, null or a string.
pub(super) fn text_or_null(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Null) | Some(Value::String(_)))
}

/// The `dimensions` option's shape (contract/SPEC.md, "Validation").
pub(crate) fn check_dimensions(list: &Value) -> bool {
    let Some(list) = list.as_array() else { return false };
    let mut keys: HashSet<&str> = HashSet::new();
    let mut value_keys: HashSet<String> = HashSet::new();
    let value_key = |k: Option<&Value>| -> Option<String> {
        let k = k?.as_str()?;
        // Not only digits (a width), and not ending in "2x" (a name's last "2x" marks a high-density copy).
        (KEY.is_match(k) && !digits(k) && k != "2x" && !k.ends_with("-2x")).then(|| k.to_string())
    };
    for d in list {
        let Some(m) = d.as_object() else { return false };
        if !m.keys().all(|k| matches!(k.as_str(), "key" | "label" | "missing" | "values")) {
            return false;
        }
        let Some(key) = m.get("key").and_then(Value::as_str).filter(|k| KEY.is_match(k) && !keys.contains(k)) else {
            return false;
        };
        keys.insert(key);
        let built_in = key == "theme" || key == "size";
        if !text_or_null(m.get("label")) {
            return false;
        }
        match m.get("missing") {
            None | Some(Value::Null) => {}
            Some(x) if x.as_str().and_then(Missing::parse).is_some() => {}
            Some(_) => return false,
        }
        let values = match m.get("values") {
            None | Some(Value::Null) => {
                if !built_in {
                    return false;
                }
                continue;
            }
            Some(Value::Array(a)) if !a.is_empty() => a,
            Some(_) => return false,
        };
        for v in values {
            let Some(vm) = v.as_object() else { return false };
            if !vm.keys().all(|k| matches!(k.as_str(), "key" | "label" | "below")) {
                return false;
            }
            let Some(vk) = value_key(vm.get("key")).filter(|k| !value_keys.contains(k)) else { return false };
            value_keys.insert(vk);
            if !text_or_null(vm.get("label")) {
                return false;
            }
            match vm.get("below") {
                None | Some(Value::Null) => {}
                Some(b) if key == "size" && size_of(Some(b)).is_some() => {}
                Some(_) => return false,
            }
        }
        if key == "size" && !values.iter().any(|v| matches!(v.get("below"), None | Some(Value::Null))) {
            return false;
        }
    }
    // The built-in values a dimension doesn't replace still count.
    for d in default_dimensions() {
        if list.iter().any(|x| {
            x.get("key").and_then(Value::as_str) == Some(&d.key) && x.get("values").is_some_and(Value::is_array)
        }) {
            continue;
        }
        for v in d.values {
            if !value_keys.insert(v.key) {
                return false;
            }
        }
    }
    true
}

/// The built-in dimensions with the option's changes, then the option's own (already checked).
pub(crate) fn resolve_dimensions(list: Option<&Value>) -> Vec<Dimension> {
    let given: &[Value] = list.and_then(Value::as_array).map_or(&[], Vec::as_slice);
    let resolve = |d: &Value, base: Option<&Dimension>| -> Dimension {
        let key = d["key"].as_str().unwrap().to_string();
        let label = d.get("label").and_then(Value::as_str).map(str::to_string);
        let missing = d.get("missing").and_then(Value::as_str).and_then(Missing::parse);
        let values = match d.get("values").and_then(Value::as_array) {
            Some(vs) => vs
                .iter()
                .map(|v| {
                    let vk = v["key"].as_str().unwrap();
                    DimensionValue {
                        key: vk.into(),
                        label: v.get("label").and_then(Value::as_str).unwrap_or(vk).into(),
                        below: v.get("below").and_then(|b| size_of(Some(b))),
                        shape: None,
                    }
                })
                .collect(),
            None => base.unwrap().values.clone(),
        };
        Dimension {
            label: label.or_else(|| base.map(|b| b.label.clone())).unwrap_or_else(|| key.clone()),
            missing: missing.or(base.map(|b| b.missing)).unwrap_or(Missing::First),
            key,
            values,
        }
    };
    let defaults = default_dimensions();
    let mut out: Vec<Dimension> = defaults
        .iter()
        .map(|base| match given.iter().find(|x| x["key"].as_str() == Some(&base.key)) {
            Some(d) => resolve(d, Some(base)),
            None => base.clone(),
        })
        .collect();
    for d in given {
        if !defaults.iter().any(|base| d["key"].as_str() == Some(&base.key)) {
            out.push(resolve(d, None));
        }
    }
    out
}
