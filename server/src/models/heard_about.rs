//! "How did you hear about VisualCI?", asked once on the first onboarding screen (every sign-up comes through GitHub or
//! an MCP client's sign-in, so there's no form to put it on). The keys are stored, so a label can change but a key
//! can't. An answer never stops anything: a key we don't offer is dropped, never refused.

use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Choice {
    pub key: &'static str,
    /// On the card.
    pub label: &'static str,
    /// On /staff and in the admin tools: "AI assistant: Claude".
    pub short_label: &'static str,
    /// The text box's label, for the answers that have one.
    pub detail_label: Option<&'static str>,
}

pub const DETAIL_MAX: usize = 255;

pub const OPTIONS: &[Choice] = &[
    Choice {
        key: "search",
        label: "Google or another search engine",
        short_label: "Search",
        detail_label: Some("What did you search for?"),
    },
    Choice {
        key: "ai_assistant",
        label: "An AI assistant (ChatGPT, Claude, Gemini, ...)",
        short_label: "AI assistant",
        detail_label: Some("Which one?"),
    },
    Choice { key: "colleague", label: "A colleague or friend", short_label: "Colleague or friend", detail_label: None },
    Choice {
        key: "article",
        label: "A blog post or article",
        short_label: "Blog post or article",
        detail_label: Some("Which one?"),
    },
    Choice {
        key: "social",
        label: "X, LinkedIn, Reddit or Hacker News",
        short_label: "Social media",
        detail_label: Some("Which one?"),
    },
    Choice {
        key: "directory",
        label: "An MCP or software directory",
        short_label: "Directory",
        detail_label: Some("Which one?"),
    },
    Choice { key: "github", label: "GitHub", short_label: "GitHub", detail_label: None },
    Choice {
        key: "docspring",
        label: "I'm a DocSpring customer",
        short_label: "DocSpring customer",
        detail_label: None,
    },
    Choice { key: "other", label: "Other", short_label: "Other", detail_label: Some("Where did you hear about us?") },
];

/// What goes on the user: a key we offer (else nothing) and its detail as one clean line of at most 255 characters.
pub fn clean(source: Option<&str>, detail: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(option) = source.and_then(|s| OPTIONS.iter().find(|o| o.key == s)) else { return (None, None) };
    let detail = detail
        .map(|d| d.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>())
        .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
        .map(|d| d.chars().take(DETAIL_MAX).collect::<String>())
        .filter(|d| !d.is_empty() && option.detail_label.is_some());
    (Some(option.key.to_string()), detail)
}

/// "AI assistant: Claude", or None when there's no answer.
pub fn summary(source: Option<&str>, detail: Option<&str>) -> Option<String> {
    let source = source.filter(|s| !s.is_empty())?;
    let label = OPTIONS.iter().find(|o| o.key == source).map_or(source, |o| o.short_label);
    Some(match detail.filter(|d| !d.is_empty()) {
        Some(d) => format!("{label}: {d}"),
        None => label.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_keys_are_dropped_and_details_are_one_clean_line() {
        assert_eq!(clean(Some("nope"), Some("x")), (None, None));
        assert_eq!(clean(None, None), (None, None));
        let (s, d) = clean(Some("ai_assistant"), Some("  Claude\n\tCode\u{7} "));
        assert_eq!((s.as_deref(), d.as_deref()), (Some("ai_assistant"), Some("Claude Code")));
        let (_, d) = clean(Some("other"), Some(&"x".repeat(400)));
        assert_eq!(d.map(|d| d.len()), Some(DETAIL_MAX));
        assert_eq!(clean(Some("github"), Some("ignored")), (Some("github".into()), None), "no box, no detail");
        assert_eq!(summary(Some("ai_assistant"), Some("Claude")).as_deref(), Some("AI assistant: Claude"));
        assert_eq!(summary(Some("legacy_key"), None).as_deref(), Some("legacy_key"));
    }
}
