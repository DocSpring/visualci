//! What a manifest item gives the variant it sets beyond its size and thumbnail: the placeholders shown until its
//! image loads (SPEC.md, "Input").

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A#[0-9A-Fa-f]{6}\z").unwrap());
static THUMBHASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?\z").unwrap());

/// An item's `color` and `thumbhash`. A color that isn't `#rrggbb` (either case; lower-cased here) or a thumbhash
/// that isn't 8 to 100 characters of standard padded base64 is ignored, never an error.
pub(crate) fn placeholders(item: &Value) -> (Option<String>, Option<String>) {
    let color = item.get("color").and_then(Value::as_str).filter(|c| COLOR.is_match(c)).map(str::to_ascii_lowercase);
    let hash = item
        .get("thumbhash")
        .and_then(Value::as_str)
        .filter(|h| (8..=100).contains(&h.len()) && THUMBHASH.is_match(h))
        .map(str::to_string);
    (color, hash)
}
