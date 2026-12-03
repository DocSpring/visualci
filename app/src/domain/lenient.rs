//! Numbers that may arrive as strings (`"12"` for 12) in the REST API's bodies: a client that quotes everything, or
//! builds its JSON from environment variables, gets the number it meant instead of "invalid type: string". A string
//! that isn't a number is still an error naming the field. MCP tools get the same from `mcp::coerce_numbers`.

use std::{fmt::Display, str::FromStr};

use serde::{Deserialize, Deserializer, de::Error};

/// Read the value as JSON first, then the number from it. An untagged enum (number or string) can't be used here:
/// with serde_json's `arbitrary_precision` on, which the app's dependencies turn on, a number reaches it as a private
/// map and matches neither variant, so `"threshold": 0.1` was refused. `serde_json::Value` understands that map, and its
/// numbers print exactly as sent, so parsing the text gives the same number for integers and floats alike.
fn read<T: FromStr>(v: &serde_json::Value) -> Result<T, String>
where
    T::Err: Display,
{
    match v {
        serde_json::Value::Number(n) => {
            let text = n.to_string();
            text.parse().map_err(|e| format!("{text} isn't a number of this kind: {e}"))
        }
        serde_json::Value::String(s) => s.trim().parse().map_err(|e| format!("{s:?} isn't a number: {e}")),
        other => Err(format!("expected a number, or a string holding one, not {other}")),
    }
}

/// A number, or a string holding one.
///
/// # Errors
/// When it's neither.
pub fn number<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr,
    T::Err: Display,
{
    read(&serde_json::Value::deserialize(d)?).map_err(D::Error::custom)
}

/// An optional number, or a string holding one (`null` and a missing field are `None`).
///
/// # Errors
/// When it's neither.
pub fn optional<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr,
    T::Err: Display,
{
    match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => Ok(None),
        v => read(&v).map(Some).map_err(D::Error::custom),
    }
}

#[cfg(test)]
mod tests {
    #[derive(serde::Deserialize, Debug)]
    struct Body {
        #[serde(deserialize_with = "super::number")]
        size: i64,
        #[serde(default, deserialize_with = "super::optional")]
        shard: Option<i32>,
        #[serde(default, deserialize_with = "super::optional")]
        threshold: Option<f64>,
    }

    /// A bare float (`"threshold": 0.1`). With serde_json's `arbitrary_precision` on (the app's dependencies turn it
    /// on), an untagged enum sees a number as a private map and matches no variant: every upload with
    /// `--threshold` was refused with 422 from the cutover until this test (3 Dec 2026).
    #[test]
    fn reads_bare_floats_and_integers() {
        let b: Body = serde_json::from_str(r#"{"size": 12, "shard": 3, "threshold": 0.1}"#).unwrap();
        assert_eq!((b.size, b.shard, b.threshold), (12, Some(3), Some(0.1)));
        let b: Body = serde_json::from_str(r#"{"size": 1, "threshold": 1}"#).unwrap();
        assert_eq!(b.threshold, Some(1.0));
        let b: Body = serde_json::from_str(r#"{"size": 1, "threshold": 2.5e-1}"#).unwrap();
        assert_eq!(b.threshold, Some(0.25));
        let e = serde_json::from_str::<Body>(r#"{"size": 1.5}"#).unwrap_err();
        assert!(e.to_string().contains("isn't a number of this kind"), "{e}");
        let e = serde_json::from_str::<Body>(r#"{"size": true}"#).unwrap_err();
        assert!(e.to_string().contains("expected a number"), "{e}");
    }

    #[test]
    fn reads_numbers_and_numeric_strings() {
        let b: Body = serde_json::from_str(r#"{"size": "12", "shard": 3, "threshold": "0.1"}"#).unwrap();
        assert_eq!((b.size, b.shard, b.threshold), (12, Some(3), Some(0.1)));
        let b: Body = serde_json::from_str(r#"{"size": 7}"#).unwrap();
        assert_eq!((b.size, b.shard, b.threshold), (7, None, None));
        let b: Body = serde_json::from_str(r#"{"size": 7, "shard": null}"#).unwrap();
        assert_eq!(b.shard, None);
        let e = serde_json::from_str::<Body>(r#"{"size": "lots"}"#).unwrap_err();
        assert!(e.to_string().contains("\"lots\" isn't a number"), "{e}");
    }
}

/// Numbers inside untagged enums and `#[serde(flatten)]` structs go through serde's buffer, which can't hold an
/// `arbitrary_precision` number. Each place that did is read through `serde_json::Value` now: these keep it so.
#[cfg(test)]
mod arbitrary_precision {
    #[test]
    fn a_config_threshold_reads_floats() {
        let c = visualci_core::config::Config::from_json(&serde_json::json!({"threshold": 0.1})).expect("0.1");
        assert_eq!(c.threshold, Some(visualci_core::config::Threshold::All(0.1)));
        let c = visualci_core::config::Config::from_json(
            &serde_json::from_str(r#"{"threshold": {"screenshots/**": 0.25, "pdfs/**": 0}}"#).unwrap(),
        )
        .expect("by glob");
        let Some(visualci_core::config::Threshold::ByGlob(map)) = c.threshold else { panic!("by glob") };
        assert_eq!(map.get("screenshots/**"), Some(&0.25));
        assert_eq!(map.get("pdfs/**"), Some(&0.0));
    }

    #[test]
    fn update_project_args_read_numbers() {
        let a: crate::mcp::args::UpdateProjectArgs = serde_json::from_str(
            r#"{"project": "acme/web", "threshold": 0.1, "dpi": 150,
                "ignore_rules": [{"snapshots": "ios/**", "region": {"bottom": 260}}]}"#,
        )
        .expect("numbers in a flattened change");
        assert_eq!(a.project.as_deref(), Some("acme/web"));
        assert_eq!((a.change.threshold, a.change.dpi), (Some(0.1), Some(150)));
        assert_eq!(a.change.ignore_rules.map(|r| r.len()), Some(1));
    }
}
