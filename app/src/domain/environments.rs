//! Environments: where a build ran. Documents and text are the same everywhere and keep one shared baseline set
//! (environment `""`); screenshots keep a set per environment.

/// The environment of the shared set (documents and text).
pub const SHARED: &str = "";

/// The environments the CLI detects.
pub const KNOWN: &[&str] = &["ci", "local-mac", "local-linux"];

/// Whether an environment name is acceptable: lowercase letters, digits and dashes, at most 40.
#[must_use]
pub fn valid(env: &str) -> bool {
    !env.is_empty()
        && env.len() <= 40
        && env.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !env.starts_with('-')
}

/// A snapshot's environment: the build's for screenshots, the shared set for documents and text.
#[must_use]
pub fn for_kind(kind: &str, build_environment: &str) -> String {
    if kind == "image" { build_environment.to_string() } else { SHARED.to_string() }
}

/// The environments a screenshot's baseline is looked for in, in order: its own, then the closest others.
#[must_use]
pub fn search_order(environment: &str) -> Vec<String> {
    let rest: &[&str] = match environment {
        SHARED => return vec![SHARED.to_string()],
        "local-linux" => &["ci", "local-mac"],
        "local-mac" => &["ci", "local-linux"],
        "ci" => &["local-linux", "local-mac"],
        _ => &["ci", "local-linux", "local-mac"],
    };
    std::iter::once(environment).chain(rest.iter().copied()).map(str::to_string).collect()
}
