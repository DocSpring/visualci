//! Snapshot names as clients send them, normalized as they're read ([`visualci_core::snapshot_name::normalize`]: a
//! backslash is a path separator, stored as `/`). For every client: MCP `upload_snapshots`, scripts calling the API,
//! and CLIs from before it normalized too. On 6 Dec 2026 a macOS workflow's `${rel/\/tests\/snapshots\//\/}` (bash 3.2
//! keeps the backslash in the replacement) sent 229 names like `crates/egui_demo_app\/clock`. A test title with a
//! backslash in it is stored with `/` as well: the server can't tell the two apart.

use std::borrow::Cow;

use serde::{Deserialize, Deserializer};
pub use visualci_core::snapshot_name::normalize;

/// A snapshot name field, [`normalize`]d.
///
/// # Errors
/// When the value isn't a string.
pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let name = String::deserialize(d)?;
    Ok(match normalize(&name) {
        Cow::Borrowed(_) => name,
        Cow::Owned(normal) => normal,
    })
}

/// An optional snapshot name field (or a snapshot's id, which [`normalize`] leaves as it is), [`normalize`]d.
///
/// # Errors
/// When the value isn't a string or null.
pub fn deserialize_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.map(|name| normalize(&name).into_owned()))
}

/// An optional list of snapshot names, each [`normalize`]d.
///
/// # Errors
/// When the value isn't a list of strings or null.
pub fn deserialize_list<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    Ok(Option::<Vec<String>>::deserialize(d)?
        .map(|names| names.iter().map(|name| normalize(name).into_owned()).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_field_is_normalized_as_it_is_read() {
        #[derive(Deserialize)]
        struct Params {
            #[serde(deserialize_with = "deserialize")]
            name: String,
        }
        let read = |json: &str| serde_json::from_str::<Params>(json).expect("a name").name;
        assert_eq!(read(r#"{"name": "a\\/b"}"#), "a/b", "a backslash sent as JSON's \\\\");
        assert_eq!(read(r#"{"name": "a\/b"}"#), "a/b", "JSON's escaped slash is a slash already");
        assert_eq!(read(r#"{"name": "a/b"}"#), "a/b");
    }
}
