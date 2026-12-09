//! `anti_aliasing` in visualci.yml: whether pixels that look like anti-aliasing (a text or shape edge drawn a shade
//! lighter or darker) count as changes. `ignore` leaves them out, at any threshold (at 0 the colours must otherwise
//! match exactly); `count` counts them. One value for every snapshot, or values by snapshot glob, where the longest
//! matching glob wins, like `threshold`.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AntiAliasing {
    /// Anti-aliased pixels don't count as changes.
    Ignore,
    /// Anti-aliased pixels count like any other.
    Count,
}

impl AntiAliasing {
    /// As `DiffOptions::ignore_anti_aliasing`.
    #[must_use]
    pub const fn ignored(self) -> bool {
        matches!(self, Self::Ignore)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum AntiAliasingRule {
    /// One setting for every snapshot.
    All(AntiAliasing),
    /// Settings by snapshot glob: `{ "screenshots/**": "ignore", "charts/**": "count" }`.
    ByGlob(BTreeMap<String, AntiAliasing>),
}

/// Read through `serde_json::Value`, like [`super::config::Threshold`]: a string, or a map of glob to string.
impl<'de> Deserialize<'de> for AntiAliasingRule {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let read = super::config::one_or_by_glob(d, |v| match v.as_str() {
            Some("ignore") => Ok(AntiAliasing::Ignore),
            Some("count") => Ok(AntiAliasing::Count),
            _ => Err(format!("anti_aliasing is ignore or count, not {v}")),
        })?;
        Ok(read.map_or_else(Self::ByGlob, Self::All))
    }
}

impl AntiAliasingRule {
    /// The setting for the named snapshot: the single value, or the longest matching glob's.
    #[must_use]
    pub fn for_snapshot(&self, name: &str) -> Option<AntiAliasing> {
        match self {
            Self::All(a) => Some(*a),
            Self::ByGlob(map) => super::config::longest_match(map, name).copied(),
        }
    }

    /// # Errors
    /// A glob that isn't one.
    pub fn validate(&self) -> Result<(), String> {
        if let Self::ByGlob(map) = self {
            for g in map.keys() {
                super::config::glob(g).map_err(|e| format!("anti_aliasing: {e}"))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_value_or_the_longest_matching_glob() {
        let all: AntiAliasingRule = serde_json::from_str(r#""ignore""#).unwrap();
        assert_eq!(all.for_snapshot("any/thing"), Some(AntiAliasing::Ignore));
        let by: AntiAliasingRule = serde_json::from_str(r#"{"**": "ignore", "charts/**": "count"}"#).unwrap();
        assert_eq!(by.for_snapshot("charts/line"), Some(AntiAliasing::Count));
        assert_eq!(by.for_snapshot("pages/home"), Some(AntiAliasing::Ignore));
        let some: AntiAliasingRule = serde_json::from_str(r#"{"charts/**": "count"}"#).unwrap();
        assert_eq!(some.for_snapshot("pages/home"), None);
        let bad = serde_json::from_str::<AntiAliasingRule>("true").unwrap_err().to_string();
        assert!(bad.contains("anti_aliasing is ignore or count, not true"), "{bad}");
    }
}
