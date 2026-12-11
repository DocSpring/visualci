//! How much of a page may change and still count as unchanged (`max_changed` in visualci.yml and the project's
//! settings, sc-10700): a pixel count (`200px`) or a percentage of the page (`0.5%`), counted after the colour
//! threshold and masks. A page within it isn't a change to review, but it's shown as within tolerance, never hidden:
//! a tolerance can let a real change through (a 0.5% tolerance let one through for ten months, sc-10542), so PDFs and
//! text have none unless set, and a page that changes size always counts. Screenshots have a tiny one unless set
//! ([`SCREENSHOT_DEFAULT`]).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

/// A screenshot's tolerance when neither visualci.yml nor the project sets one: a few pixels, for the specks a GPU leaves
/// in one render and not the next (antvis/l7's map, Dec 2026: one lighter pixel inside a solid line, with no darker
/// neighbour, so not anti-aliasing). Too few for any real change people would want to see, and `max_changed: 0px`
/// turns it off.
pub const SCREENSHOT_DEFAULT: MaxChanged = MaxChanged::Pixels(4);

/// A page's tolerance: at most this many changed pixels, or this percentage of the page's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaxChanged {
    Pixels(u64),
    Percent(f64),
}

impl MaxChanged {
    /// Whether a page whose diff changed `pixels`, `fraction` of the page (0 to 1), is within it.
    #[must_use]
    pub fn allows(&self, pixels: u64, fraction: f64) -> bool {
        match *self {
            Self::Pixels(n) => pixels <= n,
            // A page exactly at the limit is within it, whatever the float rounding of its fraction.
            Self::Percent(p) => fraction * 100.0 <= p + 1e-9,
        }
    }

    /// Whether this lets through more than `base` (none, or a smaller value of the same unit; a value in another unit
    /// can't be compared, so it counts as more): a build that widens the tolerance has it reviewed.
    #[must_use]
    pub fn wider_than(&self, base: Option<&Self>) -> bool {
        match (self, base) {
            (_, None) => true,
            (Self::Pixels(a), Some(Self::Pixels(b))) => a > b,
            (Self::Percent(a), Some(Self::Percent(b))) => a > b,
            _ => true,
        }
    }
}

impl FromStr for MaxChanged {
    type Err = String;

    /// `200px` or `0.5%`; a bare number has no unit, so it's refused rather than guessed.
    fn from_str(s: &str) -> Result<Self, String> {
        let t = s.trim();
        let bad = || format!("max_changed is a pixel count or a percentage of the page, like 200px or 0.5%, not {s:?}");
        if let Some(n) = t.strip_suffix("px") {
            return n.trim().parse::<u64>().map(Self::Pixels).map_err(|_| bad());
        }
        let p: f64 = t.strip_suffix('%').ok_or_else(bad)?.trim().parse().map_err(|_| bad())?;
        if !(0.0..=100.0).contains(&p) {
            return Err(format!("max_changed must be between 0% and 100%, not {s:?}"));
        }
        Ok(Self::Percent(p))
    }
}

impl fmt::Display for MaxChanged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pixels(n) => write!(f, "{n}px"),
            Self::Percent(p) => write!(f, "{p}%"),
        }
    }
}

impl Serialize for MaxChanged {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for MaxChanged {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for MaxChanged {
    fn schema_name() -> Cow<'static, str> {
        "MaxChanged".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": r"^\s*(\d+\s*px|\d+(\.\d+)?\s*%)\s*$",
            "description": "A pixel count (`200px`) or a percentage of the page (`0.5%`).",
            "examples": ["200px", "0.5%"]
        })
    }
}

/// `max_changed` in visualci.yml: one value for every snapshot, or values by snapshot glob, where the longest matching
/// glob wins.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Tolerance {
    /// One tolerance for every snapshot.
    All(MaxChanged),
    /// Tolerances by snapshot glob: `{ "screenshots/**": "200px", "pdfs/**": "0.5%" }`.
    ByGlob(BTreeMap<String, MaxChanged>),
}

/// Read through `serde_json::Value`, like [`super::config::Threshold`]: a string, or a map of glob to string.
impl<'de> Deserialize<'de> for Tolerance {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let read = super::config::one_or_by_glob(d, |v| {
            v.as_str().ok_or_else(|| format!("max_changed is a string like 200px or 0.5%, not {v}"))?.parse()
        })?;
        Ok(read.map_or_else(Self::ByGlob, Self::All))
    }
}

impl Tolerance {
    /// The tolerance for the named snapshot: the single value, or the longest matching glob's.
    #[must_use]
    pub fn for_snapshot(&self, name: &str) -> Option<MaxChanged> {
        match self {
            Self::All(t) => Some(*t),
            Self::ByGlob(map) => super::config::longest_match(map, name).copied(),
        }
    }

    /// # Errors
    /// A glob that isn't one (each value was checked as it was read).
    pub fn validate(&self) -> Result<(), String> {
        if let Self::ByGlob(map) = self {
            for g in map.keys() {
                super::config::glob(g).map_err(|e| format!("max_changed: {e}"))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tolerance_tests.rs"]
mod tests;
