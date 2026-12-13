//! `visualci.yml` keys a release doesn't know: a top-level key from a newer VisualCI (a newer CLI's, a newer
//! server's or the docs') is set aside rather than failing the whole file, so the CLI and the server can each be older
//! than the file. The CLI sends such a key as written, and the server applies it if it knows it, or warns on the build
//! when it doesn't. Only top-level keys: an unknown field inside a known one is more likely a typo, and still fails.

use serde_json::{Map, Value};

use crate::config::Config;

/// The top-level keys this release knows, from the file's JSON Schema (built once).
#[must_use]
pub fn known() -> &'static [String] {
    static KNOWN: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        let schema = Config::json_schema();
        schema["properties"].as_object().map(|p| p.keys().cloned().collect()).unwrap_or_default()
    });
    &KNOWN
}

/// The file without the top-level keys this release doesn't know.
#[must_use]
pub fn known_only(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(o) = value.as_object_mut() {
        o.retain(|k, _| known().contains(k));
    }
    value
}

/// The top-level keys of `value` this release doesn't know, with their values, in name order.
#[must_use]
pub fn unknown(value: &Value) -> Map<String, Value> {
    let mut keys: Vec<(&String, &Value)> =
        value.as_object().map(|o| o.iter().filter(|(k, _)| !known().contains(k)).collect()).unwrap_or_default();
    keys.sort_by_key(|(k, _)| *k);
    keys.into_iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Parse `visualci.yml`'s text as [`Config::from_yaml`] does, setting aside the top-level keys this release doesn't
/// know: the config, and those keys as written.
///
/// # Errors
/// [`Config::from_yaml`]'s, for a file that fails with no unknown top-level key, or the error in what's left.
pub fn from_yaml(text: &str) -> Result<(Config, Map<String, Value>), String> {
    let error = match Config::from_yaml(text) {
        Ok(config) => return Ok((config, Map::new())),
        Err(error) => error,
    };
    let Ok(value) = serde_norway::from_str::<Value>(text) else { return Err(error) };
    let newer = unknown(&value);
    if newer.is_empty() {
        return Err(error);
    }
    Ok((Config::from_json(&known_only(&value))?, newer))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_key_from_a_newer_release_is_set_aside_and_a_nested_typo_still_fails() {
        let (config, newer) = super::from_yaml("threshold: 0.1\nzeta: 1\nalpha:\n  x: 1\n").unwrap();
        assert_eq!(config.threshold.as_ref().and_then(|t| t.for_snapshot("a")), Some(0.1));
        assert_eq!(serde_json::Value::Object(newer), json!({ "alpha": { "x": 1 }, "zeta": 1 }));
        let (_, none) = super::from_yaml("threshold: 0.1\n").unwrap();
        assert!(none.is_empty());
        let nested = super::from_yaml("pdf:\n  zeta: 1\n").unwrap_err();
        assert!(nested.contains("unknown field `zeta`"), "{nested}");
        let both = super::from_yaml("zeta: 1\nthreshold: 7\n").unwrap_err();
        assert!(!both.is_empty(), "a bad value beside a newer key still fails");
    }
}
