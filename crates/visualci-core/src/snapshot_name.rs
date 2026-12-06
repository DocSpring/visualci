//! Snapshot names: a backslash is a path separator, stored as `/`, so a snapshot keeps one name whichever OS (or
//! shell) built it. The server normalizes every name it's sent (the app's `domain::snapshot_names`), and the CLI the
//! names it sends, so the groups and manifest it hashes match what the server stores. A test title with a backslash in
//! it (`renders \ escapes`) is stored with `/` too: the server can't tell the two apart.

use std::borrow::Cow;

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
}
