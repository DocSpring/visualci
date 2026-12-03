//! Sending one email through Postmark's API (`VISUALCI_POSTMARK_SERVER_TOKEN`, `VISUALCI_MAIL_FROM`,
//! `VISUALCI_MAIL_REPLY_TO`). Without a token, nothing is sent and the outbox keeps the emails pending.

use laravel::http::client;
use serde_json::json;

use crate::config::Postmark;

/// Send one email with its text and HTML bodies.
///
/// # Errors
/// When Postmark can't be reached or refuses the message.
pub async fn send(
    config: &Postmark,
    token: &str,
    to: &str,
    subject: &str,
    text: &str,
    html: &str,
    reply_to: Option<&str>,
) -> laravel::Result<()> {
    let body = json!({
        "From": config.from,
        "To": to,
        "ReplyTo": reply_to.unwrap_or(&config.reply_to),
        "Subject": subject,
        "TextBody": text,
        "HtmlBody": html,
        "MessageStream": "outbound",
    });
    let response = client::post("https://api.postmarkapp.com/email")
        .header("X-Postmark-Server-Token", token)
        .accept_json()
        .timeout(std::time::Duration::from_secs(10))
        .json(&body)
        .await?;
    if !response.successful() {
        let detail: serde_json::Value = response.json().unwrap_or_default();
        return Err(laravel::Error::msg(format!("Postmark: HTTP {}: {}", response.status(), detail["Message"])));
    }
    Ok(())
}
