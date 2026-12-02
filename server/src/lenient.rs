//! Numbers that may arrive as strings (`"12"` for 12) in the REST API's bodies: a client that quotes everything, or
//! builds its JSON from environment variables, gets the number it meant instead of "invalid type: string". A string
//! that isn't a number is still an error naming the field. MCP tools get the same from `mcp::coerce_numbers`.

use std::{fmt::Display, str::FromStr};

use serde::{Deserialize, Deserializer, de::Error};

#[derive(Deserialize)]
#[serde(untagged)]
enum NumberOrString<T> {
    Number(T),
    String(String),
}

fn read<T: FromStr>(v: NumberOrString<T>) -> Result<T, String>
where
    T::Err: Display,
{
    match v {
        NumberOrString::Number(n) => Ok(n),
        NumberOrString::String(s) => s.trim().parse().map_err(|e| format!("{s:?} isn't a number: {e}")),
    }
}

/// A number, or a string holding one.
///
/// # Errors
/// When it's neither.
pub fn number<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + FromStr,
    T::Err: Display,
{
    read(NumberOrString::<T>::deserialize(d)?).map_err(D::Error::custom)
}

/// An optional number, or a string holding one (`null` and a missing field are `None`).
///
/// # Errors
/// When it's neither.
pub fn optional<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + FromStr,
    T::Err: Display,
{
    match Option::<NumberOrString<T>>::deserialize(d)? {
        None => Ok(None),
        Some(v) => read(v).map(Some).map_err(D::Error::custom),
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
