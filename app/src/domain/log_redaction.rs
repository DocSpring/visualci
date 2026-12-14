//! What the admin `logs` tool masks in a production log line before staff or their agents read it
//! ([`super::logs`]): credentials of every kind VisualCI handles or passes on, whole webhook URLs (the URL is the
//! secret), the query strings of other URLs (presigned links sign theirs), and the last part of IP addresses. Emails are
//! swapped for the user's id by the caller ([`emails`] finds them), or masked when no user has one.
//!
//! Masking is by pattern, so it's a second line: log lines shouldn't carry secrets in the first place.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a redaction pattern compiles")
}

/// Headers whose value is a credential.
const HEADERS: &str = "authorization|proxy-authorization|cookie|set-cookie|x-hub-signature(?:-256)?|x-gitlab-token";
/// Setting names (the end of a key) whose value is a secret.
const SETTINGS: &str = "secret|password|passwd|token|api_key|apikey|private_key|signing_key";

/// Each rule's pattern and what replaces a match, in order: webhook URLs before URLs in general, and tokens before the
/// `key=value` rule that would leave part of one.
static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        // Webhook URLs, whole: Slack, Discord, Teams, Google Chat, Zapier, and any URL with a hook in its path.
        (
            re(
                r#"(?i)https?://(?:hooks\.slack\.com|(?:[a-z0-9-]+\.)?discord(?:app)?\.com/api/webhooks|[a-z0-9.-]*webhook\.office\.com|chat\.googleapis\.com|hooks\.zapier\.com)[^\s"'<>]*"#,
            ),
            "[webhook URL]",
        ),
        (re(r#"(?i)https?://[^\s"'<>/]+/[^\s"'<>?]*hook[^\s"'<>]*"#), "[webhook URL]"),
        // A presigned URL's signature, wherever it appears, and every other URL's query string and userinfo.
        (re(r#"(?i)X-Amz-(?:Signature|Credential|Security-Token)=[^&\s"'<>]+"#), "X-Amz-[redacted]"),
        (re(r#"(?i)(https?://[^\s"'<>?]+)\?[^\s"'<>]+"#), "$1?[redacted]"),
        // Userinfo in a URL of any scheme: postgres://user:<password>@db, redis://:<password>@cache.
        (re(r#"(?i)\b([a-z][a-z0-9+.-]*://)[^\s"'<>/@]+@"#), "$1[redacted]@"),
        // Private keys in PEM, to their END line or the end of what's left of the line (a line cut short).
        (re(r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)"), "[private key]"),
        // Tokens: GitHub's, VisualCI's own (vcu_, vci_, vco_, vcr_, vcs_ and the rest) and JWTs.
        (re(r"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})"), "[github token]"),
        (re(r"\bvc[a-z]_[A-Za-z0-9_-]{8,}"), "[visualci token]"),
        // Stripe's secret and restricted keys and webhook secrets, and AWS-style access key ids (R2's).
        (re(r"\b(?:[sr]k_(?:live|test)_[A-Za-z0-9]{10,}|whsec_[A-Za-z0-9+/=]{10,})"), "[stripe secret]"),
        (re(r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b"), "[access key id]"),
        (re(r"\beyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]*"), "[jwt]"),
        (re(r"(?i)\bbearer\s+[A-Za-z0-9._~+/=-]+"), "Bearer [redacted]"),
        // Headers and settings that are secrets whatever their value looks like: a quoted value keeps its quotes, a
        // header's bare value runs to the end of the line (`Basic <credentials>`), a setting's to the next space.
        (re(&format!(r#"(?i)\b({HEADERS})("\s*:\s*")(?:[^"\\]|\\.)*""#)), "$1$2[redacted]\""),
        (re(&format!(r#"(?i)\b({HEADERS})(\s*[:=]\s*)[^",}}\n]+"#)), "$1$2[redacted]"),
        (re(&format!(r#"(?i)\b([a-z_-]*(?:{SETTINGS}))("\s*:\s*")(?:[^"\\]|\\.)*""#)), "$1$2[redacted]\""),
        (re(&format!(r#"(?i)\b([a-z_-]*(?:{SETTINGS}))(\s*[:=]\s*)[^\s",}}&]+"#)), "$1$2[redacted]"),
        // IPv4 addresses lose their last part.
        (
            re(
                r"\b((?:25[0-5]|2[0-4]\d|1?\d?\d)\.(?:25[0-5]|2[0-4]\d|1?\d?\d)\.(?:25[0-5]|2[0-4]\d|1?\d?\d))\.(?:25[0-5]|2[0-4]\d|1?\d?\d)\b",
            ),
            "$1.x",
        ),
    ]
});

static EMAIL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}\b"));

/// The email addresses in some lines, lowercased, each once: for the caller to look up.
#[must_use]
pub fn emails<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in lines {
        for m in EMAIL.find_iter(line) {
            let email = m.as_str().to_lowercase();
            if !found.contains(&email) {
                found.push(email);
            }
        }
    }
    found
}

/// The line with its secrets masked, and each email swapped for `user:<id>` from `users` (lowercased email to id), or
/// `[email]` for one no user has.
#[must_use]
pub fn redact(line: &str, users: &HashMap<String, i64>) -> String {
    let mut out = RULES.iter().fold(line.to_string(), |s, (re, with)| re.replace_all(&s, *with).into_owned());
    out = EMAIL
        .replace_all(&out, |c: &Captures| match users.get(&c[0].to_lowercase()) {
            Some(id) => format!("user:{id}"),
            None => "[email]".to_string(),
        })
        .into_owned();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up credential of `len` characters after `prefix`, built here so no scanner reads a token in the source.
    fn fake(prefix: &str, len: usize) -> String {
        format!("{prefix}{}", "A1b2C3d4".repeat(len / 8 + 1).get(..len).unwrap_or_default())
    }

    fn masked(line: &str) -> String {
        redact(line, &HashMap::new())
    }

    #[test]
    fn webhook_urls_are_masked_whole() {
        let slack = format!("posting to https://hooks.slack.com/services/T000/B000/{}", fake("", 24));
        assert_eq!(masked(&slack), "posting to [webhook URL]");
        let discord = format!("https://discord.com/api/webhooks/123/{}", fake("", 30));
        assert_eq!(masked(&discord), "[webhook URL]");
        let own = "delivery to https://ci.example.test/visualci/hook/42 failed: 502";
        assert_eq!(masked(own), "delivery to [webhook URL] failed: 502");
    }

    #[test]
    fn webhook_secrets_and_headers_are_masked() {
        let line =
            format!(r#"{{"webhook_secret":"{}","x-hub-signature-256":"sha256=abc","cookie":"s=1"}}"#, fake("", 20));
        assert_eq!(
            masked(&line),
            r#"{"webhook_secret":"[redacted]","x-hub-signature-256":"[redacted]","cookie":"[redacted]"}"#
        );
        assert_eq!(masked("authorization: Basic Zm9vOmJhcg=="), "authorization: [redacted]");
        assert_eq!(masked("password=hunter2 next"), "password=[redacted] next");
        // A quoted value with an escaped quote inside is masked to its real closing quote
        let key = "password";
        let escaped = format!(r#"{{"{key}":"{}\"{}","next":1}}"#, "ab", "cd");
        assert_eq!(masked(&escaped), format!(r#"{{"{key}":"[redacted]","next":1}}"#));
    }

    #[test]
    fn github_tokens_are_masked() {
        for prefix in ["ghs_", "ghp_", "gho_", "ghu_", "ghr_"] {
            assert_eq!(masked(&format!("token {} ok", fake(prefix, 36))), "token [github token] ok", "{prefix}");
        }
        assert_eq!(masked(&format!("used {}", fake("github_pat_", 60))), "used [github token]");
    }

    #[test]
    fn visualci_tokens_jwts_and_bearer_values_are_masked() {
        assert_eq!(masked(&format!("project {}", fake("vci_", 32))), "project [visualci token]");
        let jwt = format!("{}.{}.{}", fake("eyJ", 20), fake("eyJ", 40), fake("", 43));
        assert_eq!(masked(&format!("id token {jwt} refused")), "id token [jwt] refused");
        assert_eq!(masked(&format!("Bearer {}", fake("", 40))), "Bearer [redacted]");
    }

    #[test]
    fn presigned_signatures_and_query_strings_are_masked() {
        let url = format!(
            "GET https://blobs.example.test/b/abc.png?X-Amz-Algorithm=AWS4&X-Amz-Signature={} 403",
            fake("", 64)
        );
        assert_eq!(masked(&url), "GET https://blobs.example.test/b/abc.png?[redacted] 403");
        // A signature on its own, outside a URL
        assert_eq!(masked(&format!("sig X-Amz-Signature={}", fake("", 64))), "sig X-Amz-[redacted]");
        let userinfo = format!("https://{}:{}@example.test/x", "user", "pw");
        assert_eq!(masked(&userinfo), "https://[redacted]@example.test/x");
        let db = format!("connecting to postgres://visualci:{}@db:5432/app failed", fake("", 16));
        assert_eq!(masked(&db), "connecting to postgres://[redacted]@db:5432/app failed");
        let cache = format!("redis://:{}@cache:6379 refused", fake("", 16));
        assert_eq!(masked(&cache), "redis://[redacted]@cache:6379 refused");
    }

    #[test]
    fn emails_become_user_ids_and_ips_lose_their_last_part() {
        let line = "sign-in by Ada@Example.test from 203.0.113.77, invite to bob@example.test";
        assert_eq!(emails([line]), ["ada@example.test", "bob@example.test"]);
        let users = HashMap::from([("ada@example.test".to_string(), 7)]);
        assert_eq!(redact(line, &users), "sign-in by user:7 from 203.0.113.x, invite to [email]");
    }

    #[test]
    fn stripe_keys_access_key_ids_and_private_keys_are_masked() {
        for prefix in ["sk_live_", "sk_test_", "rk_live_", "rk_test_", "whsec_"] {
            assert_eq!(masked(&format!("key {} set", fake(prefix, 24))), "key [stripe secret] set", "{prefix}");
        }
        assert_eq!(masked(&format!("r2 {} ok", fake("AKIA", 16).to_uppercase())), "r2 [access key id] ok");
        assert_eq!(masked(&format!("r2 {} ok", fake("ASIA", 16).to_uppercase())), "r2 [access key id] ok");
        let kind = "RSA PRIVATE KEY";
        let pem = format!("-----BEGIN {kind}-----\\n{}\\n-----END {kind}-----", fake("", 64));
        assert_eq!(
            masked(&format!(r#"{{"key":"x","pem":"{pem}","n":1}}"#)),
            r#"{"key":"x","pem":"[private key]","n":1}"#
        );
        // Cut before its END line: masked to the end
        assert_eq!(masked(&format!("key: -----BEGIN {kind}-----\\n{}", fake("", 40))), "key: [private key]");
    }

    #[test]
    fn ordinary_lines_are_left_alone() {
        let line = r#"{"level":"info","message":"build 42 processed","fields":{"snapshots":12,"token_count":3}}"#;
        assert_eq!(masked(line), line);
        assert_eq!(masked("renderer 0.2.98 ready"), "renderer 0.2.98 ready");
    }
}
