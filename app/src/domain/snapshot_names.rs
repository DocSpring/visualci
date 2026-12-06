//! Snapshot names as clients send them: a backslash is a path separator, stored as `/`, so a snapshot keeps one name
//! whichever OS (or shell) built it. The CLI sends `/` already; this covers every other client (MCP `upload_snapshots`,
//! scripts calling the API). On 6 Dec 2026 a macOS workflow's `${rel/\/tests\/snapshots\//\/}` (bash 3.2 keeps the
//! backslash in the replacement) sent 229 names like `crates/egui_demo_app\/clock`.

use std::borrow::Cow;

use serde::{Deserialize, Deserializer};

/// `name` with its backslashes as `/`. A backslash beside a slash or another backslash (an escaped slash, `a\/b`, or a
/// doubled one, `a\\b`) joins that separator rather than adding one. A name with no backslash is returned as it is,
/// `//` and all.
#[must_use]
pub fn normalize(name: &str) -> Cow<'_, str> {
    if !name.contains('\\') {
        return Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
        } else if !out.ends_with('/') && chars.peek() != Some(&'/') {
            out.push('/');
        }
    }
    Cow::Owned(out)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backslashes_are_slashes_and_other_names_are_left_alone() {
        for (sent, stored) in [
            (r"crates/egui_demo_app\/clock", "crates/egui_demo_app/clock"),
            (r"screens\login\dark", "screens/login/dark"),
            (r"a/\b", "a/b"),
            (r"a\\b", "a/b"),
            (r"Button > renders \ escapes", "Button > renders / escapes"),
        ] {
            assert_eq!(normalize(sent), stored, "{sent}");
        }
        for name in ["screens/login/dark", "a//b", "/leading", "trailing/", "Bézier Curve", ""] {
            assert!(matches!(normalize(name), Cow::Borrowed(n) if n == name), "{name} is left as it is");
        }
    }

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
