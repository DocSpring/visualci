//! Transactional email through Postmark (`settings.email`). Without settings, nothing is sent.

use loco_rs::prelude::*;
use serde_json::json;

use crate::settings::EmailSettings;

/// One plain-text email.
pub struct Message<'a> {
    pub to: &'a str,
    pub subject: &'a str,
    pub text: &'a str,
    /// Where a reply goes, when not `settings.reply_to`: the customer, for the team's notifications about them, so a
    /// reply from Intercom reaches them directly.
    pub reply_to: Option<&'a str>,
}

/// Send `m` through Postmark's API.
///
/// # Errors
/// When Postmark can't be reached or refuses the message.
pub async fn send(settings: &EmailSettings, m: &Message<'_>) -> Result<()> {
    send_with_html(settings, m, None).await
}

/// Send `m` with an HTML body as well as its text.
///
/// # Errors
/// When Postmark can't be reached or refuses the message.
pub async fn send_with_html(settings: &EmailSettings, m: &Message<'_>, html: Option<&str>) -> Result<()> {
    let mut body = json!({
        "From": settings.from,
        "To": m.to,
        "ReplyTo": m.reply_to.unwrap_or(&settings.reply_to),
        "Subject": m.subject,
        "TextBody": m.text,
        "MessageStream": "outbound",
    });
    if let Some(html) = html {
        body["HtmlBody"] = json!(html);
    }
    let response = reqwest::Client::new()
        .post("https://api.postmarkapp.com/email")
        .header("X-Postmark-Server-Token", &settings.postmark_server_token)
        .header("Accept", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| Error::string(&format!("Postmark: {e}")))?;
    if !response.status().is_success() {
        let status = response.status();
        let body: serde_json::Value = response.json().await.unwrap_or_default();
        return Err(Error::string(&format!("Postmark: HTTP {status}: {}", body["Message"])));
    }
    Ok(())
}
