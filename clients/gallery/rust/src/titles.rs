//! A screen's title and caption (SPEC.md, "Screens"): the screens option's, else its manifest items' (visualci.yml's
//! gallery.entries), else a title made from its key.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// camelCase and acronyms into words (newSession, APIKeys), keeping iOS and iPhone whole.
fn words(part: &str) -> String {
    static LONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|[^A-Za-z0-9])([a-z])([A-Z])").unwrap());
    static CAMEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([a-z0-9])([A-Z])").unwrap());
    static ACRONYM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([A-Z])([A-Z][a-z])").unwrap());
    static RUNS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[-_ ]+").unwrap());
    let part = LONE.replace_all(part, "${1}${2}\u{1f}${3}");
    let part = CAMEL.replace_all(&part, "${1} ${2}");
    let part = ACRONYM.replace_all(&part, "${1} ${2}").replace('\u{1f}', "");
    RUNS.replace_all(&part, " ").trim_matches(' ').to_string()
}

/// `["billing", "free"]` → "Billing, free"; `["newSession"]` → "New session"; `["iOSSettings"]` → "iOS settings".
#[must_use]
pub fn humanize(segments: &[&str]) -> String {
    static CAPITALISED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z][a-z0-9]+$").unwrap());
    static INNER_CAPITAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^ ,]+?[A-Z]").unwrap());
    let mut lead = true;
    let text = segments
        .iter()
        .map(|segment| {
            words(segment)
                .split(' ')
                .map(|word| {
                    let keep = lead || !CAPITALISED.is_match(word);
                    if !word.is_empty() {
                        lead = false;
                    }
                    if keep { word.to_string() } else { word.to_ascii_lowercase() }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join(", ");
    // A first word with a capital after its first letter (iOS, iPhone, eBay) keeps its case.
    if INNER_CAPITAL.is_match(&text) {
        return text;
    }
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => text,
    }
}

/// A screen's title and caption from its items: the first non-empty string `title` and `description`.
#[derive(Default)]
pub struct Words {
    pub title: Option<String>,
    pub caption: Option<String>,
}

/// Each screen key's [`Words`], from the items and the keys their names give.
pub fn screen_words<'a>(items: impl IntoIterator<Item = (&'a Value, &'a str)>) -> HashMap<String, Words> {
    let mut out: HashMap<String, Words> = HashMap::new();
    for (item, key) in items {
        let text = |field: &str| item.get(field).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let words = out.entry(key.to_string()).or_default();
        if words.title.is_none() {
            words.title = text("title");
        }
        if words.caption.is_none() {
            words.caption = text("description");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::humanize;

    #[test]
    fn titles_from_names() {
        let cases: [(&[&str], &str); 7] = [
            (&["billing", "free"], "Billing, free"),
            (&["newSession"], "New session"),
            (&["APIKeys"], "API keys"),
            (&["iOSSettings"], "iOS settings"),
            (&["Settings", "Profile"], "Settings, profile"),
            (&["iPhone-home"], "iPhone home"),
            (&["éclair"], "Éclair"),
        ];
        for (segments, title) in cases {
            assert_eq!(humanize(segments), title);
        }
    }
}
