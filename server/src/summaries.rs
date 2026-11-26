//! AI summaries of a build's changes, from Claude. Only changed snapshots are described, from their base, head and
//! overlay images (changed pages only) and their page text diffs. Summaries help a reviewer; they never approve.

use base64::Engine;
use loco_rs::prelude::*;
use serde::Deserialize;

use crate::settings::AnthropicSettings;

const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";

/// At most this many page images go into one request (each image is a few hundred tokens at 140 dpi).
pub const MAX_IMAGES: usize = 24;

pub struct ChangedPage {
    pub snapshot: String,
    pub page: Option<usize>,
    pub op: String,
    pub base_png: Option<Vec<u8>>,
    pub head_png: Option<Vec<u8>>,
    pub text_diff: String,
}

const SYSTEM: &str = "You review visual regression test results for a software team. Each test renders a document \
(usually a PDF page) or a screenshot; you see the approved baseline image, the new image, and a diff of the page's \
text. Describe what changed so a reviewer can decide quickly whether the change is intended. Be concrete: name the \
section, field or table, say what moved, appeared, disappeared or changed and on which page. Mention page-break \
changes (content moving to another page, pages added or removed) explicitly. Don't guess at causes or judge whether \
a change is a bug. Reply in plain text: one line per snapshot as `name: summary`, then a final line starting with \
`Overall:` that summarises the build in one sentence.";

/// Ask Claude to summarise the changed pages. Returns `(per-snapshot summaries, overall summary)`.
///
/// # Errors
/// When the API refuses the request or can't be reached.
pub async fn summarize(settings: &AnthropicSettings, pages: &[ChangedPage]) -> Result<(Vec<(String, String)>, String)> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut content = Vec::new();
    let mut images = 0;
    for page in pages {
        let label = match page.page {
            Some(p) => format!("Snapshot `{}`, page {} ({})", page.snapshot, p + 1, page.op),
            None => format!("Snapshot `{}` ({})", page.snapshot, page.op),
        };
        content.push(serde_json::json!({ "type": "text", "text": label }));
        for (which, png) in [("baseline", &page.base_png), ("new", &page.head_png)] {
            if let Some(png) = png
                && images < MAX_IMAGES
            {
                images += 1;
                content.push(serde_json::json!({ "type": "text", "text": format!("{which} image:") }));
                content.push(serde_json::json!({
                    "type": "image",
                    "source": { "type": "base64", "media_type": "image/png", "data": b64.encode(png) }
                }));
            }
        }
        if !page.text_diff.is_empty() {
            content.push(serde_json::json!({ "type": "text", "text": format!("Text diff:\n{}", page.text_diff) }));
        }
    }
    content.push(serde_json::json!({ "type": "text", "text": "Summarise the changes." }));

    let body = serde_json::json!({
        "model": settings.model,
        "max_tokens": 16000,
        "system": SYSTEM,
        "fallbacks": "default",
        "output_config": { "effort": "low" },
        "messages": [{ "role": "user", "content": content }],
    });
    let response = reqwest::Client::new()
        .post(MESSAGES_URL)
        .header("x-api-key", &settings.api_key)
        .header("anthropic-version", "2026-10-21")
        .header("anthropic-beta", "server-side-fallback-2026-07-01")
        .json(&body)
        .timeout(std::time::Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| Error::string(&format!("Claude API: {e}")))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(Error::string(&format!(
            "Claude API: HTTP {status}: {}",
            text.chars().take(500).collect::<String>()
        )));
    }

    #[derive(Deserialize)]
    struct Block {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        text: String,
    }
    #[derive(Deserialize)]
    struct Message {
        stop_reason: Option<String>,
        content: Vec<Block>,
    }
    let message: Message = serde_json::from_str(&text).map_err(|e| Error::string(&format!("Claude API reply: {e}")))?;
    if message.stop_reason.as_deref() == Some("refusal") {
        return Err(Error::string("Claude declined to summarise this build"));
    }
    let reply: String = message.content.iter().filter(|b| b.kind == "text").map(|b| b.text.as_str()).collect();
    Ok(parse_reply(&reply))
}

fn parse_reply(reply: &str) -> (Vec<(String, String)>, String) {
    let mut per_snapshot = Vec::new();
    let mut overall = String::new();
    for line in reply.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("Overall:") {
            overall = rest.trim().to_string();
        } else if let Some((name, summary)) = line.split_once(": ") {
            per_snapshot.push((name.trim_matches('`').trim().to_string(), summary.trim().to_string()));
        }
    }
    (per_snapshot, overall)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_reply() {
        let (per, overall) = parse_reply(
            "`invoice_long`: totals table moved to page 3\nreceipt: logo is larger\n\nOverall: two layout changes.",
        );
        assert_eq!(
            per,
            vec![
                ("invoice_long".to_string(), "totals table moved to page 3".to_string()),
                ("receipt".to_string(), "logo is larger".to_string()),
            ]
        );
        assert_eq!(overall, "two layout changes.");
    }
}
