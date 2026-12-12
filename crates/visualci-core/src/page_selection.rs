//! Which of a document's pages are compared (`pages` in visualci.yml, sc-12360): `1-3,last` compares a long report's
//! first three pages and its last. Every page is still drawn and aligned, so an inserted page doesn't shift the rest;
//! a page outside the selection on both sides of its pair is shown as not compared.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

/// One item of a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    /// Pages `from` to `to`, 1-based and inclusive.
    Range(u32, u32),
    /// The document's last page.
    Last,
    /// Every page.
    All,
}

/// A page selection: `all`, or a comma list of `N`, `N-M` and `last`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pages(Vec<Item>);

impl Pages {
    /// Whether the selection is every page.
    #[must_use]
    pub fn is_all(&self) -> bool {
        self.0.contains(&Item::All)
    }

    /// Whether page `index` (0-based) of a document of `count` pages is selected.
    #[must_use]
    pub fn selects(&self, index: usize, count: usize) -> bool {
        let page = index as u64 + 1;
        index < count
            && self.0.iter().any(|item| match *item {
                Item::All => true,
                Item::Last => page == count as u64,
                Item::Range(from, to) => (u64::from(from)..=u64::from(to)).contains(&page),
            })
    }

    /// Whether this selects every page `other` selects, whatever the document's length: a build that selects fewer
    /// pages has its settings reviewed.
    #[must_use]
    pub fn covers(&self, other: &Self) -> bool {
        if self.is_all() {
            return true;
        }
        if other.is_all() {
            return false;
        }
        // Past the highest page either names, only `last` moves: lengths up to two beyond it show every difference.
        let highest = self.0.iter().chain(&other.0).map(|i| if let Item::Range(_, to) = i { *to } else { 0 }).max();
        let longest = highest.unwrap_or(0) as usize + 2;
        (1..=longest).all(|count| (0..count).all(|i| !other.selects(i, count) || self.selects(i, count)))
    }
}

impl FromStr for Pages {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let bad = |part: &str| {
            format!("pages is all, or page numbers, ranges and last separated by commas, like 1-3,last, not {part:?}")
        };
        let number = |n: &str, part: &str| match n.trim().parse::<u32>() {
            Ok(0) => Err(format!("pages are numbered from 1, not 0 ({part:?})")),
            Ok(n) => Ok(n),
            Err(_) => Err(bad(part)),
        };
        let mut items = Vec::new();
        for part in s.split(',') {
            let p = part.trim();
            let item = match p {
                "all" => Item::All,
                "last" => Item::Last,
                _ => match p.split_once('-') {
                    Some((a, b)) => {
                        let (from, to) = (number(a, p)?, number(b, p)?);
                        if from > to {
                            return Err(format!("the range {p:?} in pages ends before it starts"));
                        }
                        Item::Range(from, to)
                    }
                    None => {
                        let n = number(p, p)?;
                        Item::Range(n, n)
                    }
                },
            };
            items.push(item);
        }
        Ok(Self(items))
    }
}

impl fmt::Display for Pages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts: Vec<String> = self
            .0
            .iter()
            .map(|i| match *i {
                Item::All => "all".into(),
                Item::Last => "last".into(),
                Item::Range(a, b) if a == b => a.to_string(),
                Item::Range(a, b) => format!("{a}-{b}"),
            })
            .collect();
        f.write_str(&parts.join(","))
    }
}

impl Serialize for Pages {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// A string, or a bare page number (`pages: 1` reads as YAML's integer).
fn read_one(v: &serde_json::Value) -> Result<Pages, String> {
    match v {
        serde_json::Value::String(s) => s.parse(),
        serde_json::Value::Number(n) => n.to_string().parse(),
        _ => Err(format!("pages is a string like 1-3,last, not {v}")),
    }
}

impl<'de> Deserialize<'de> for Pages {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        read_one(&serde_json::Value::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Pages {
    fn schema_name() -> Cow<'static, str> {
        "Pages".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": ["string", "integer"],
            "pattern": r"^\s*(all|(last|[1-9]\d*(\s*-\s*[1-9]\d*)?)(\s*,\s*(last|[1-9]\d*(\s*-\s*[1-9]\d*)?))*)\s*$",
            "minimum": 1,
            "description": "`all`, or page numbers, ranges and `last` separated by commas: `1-3,last`.",
            "examples": ["1-3,last", "1", "all"]
        })
    }
}

/// `pages` in visualci.yml: one selection for every document, or selections by snapshot glob, where the longest
/// matching glob wins.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum PageSelection {
    /// One selection for every document.
    All(Pages),
    /// Selections by snapshot glob: `{ "reports/**": "1-3,last" }`.
    ByGlob(BTreeMap<String, Pages>),
}

impl<'de> Deserialize<'de> for PageSelection {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let read = super::config::one_or_by_glob(d, read_one)?;
        Ok(read.map_or_else(Self::ByGlob, Self::All))
    }
}

impl PageSelection {
    /// The selection for the named snapshot: the single value, or the longest matching glob's. None compares every
    /// page.
    #[must_use]
    pub fn for_snapshot(&self, name: &str) -> Option<&Pages> {
        match self {
            Self::All(p) => Some(p),
            Self::ByGlob(map) => super::config::longest_match(map, name),
        }
    }

    /// The selection by glob (one value is the glob `**`).
    #[must_use]
    pub fn by_glob(&self) -> Vec<(String, Pages)> {
        match self {
            Self::All(p) => vec![("**".into(), p.clone())],
            Self::ByGlob(map) => map.iter().map(|(g, p)| (g.clone(), p.clone())).collect(),
        }
    }

    /// # Errors
    /// A glob that isn't one (each value was checked as it was read).
    pub fn validate(&self) -> Result<(), String> {
        if let Self::ByGlob(map) = self {
            for g in map.keys() {
                super::config::glob(g).map_err(|e| format!("pages: {e}"))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "page_selection_tests.rs"]
mod tests;
