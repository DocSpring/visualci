//! A project's Slack channel for review reminders (sc-12356): a Slack incoming webhook URL the team makes in Slack
//! (an app with Incoming Webhooks turned on, added to the channel), with no Slack sign-in on VisualCI's side. The URL
//! alone lets anyone post to the channel, so it's stored encrypted with `APP_KEY` and never shown again in full: the
//! settings show its last four characters. In production it must be `https://hooks.slack.com/...` (outside
//! production, for local work and tests, any URL a project webhook may have). Messages go through the project webhook
//! deliveries (`jobs::project_webhooks`, event [`EVENT`]), with their retries, and the URL's address is checked at
//! each delivery as a project webhook's is.

use laravel::db;

use crate::models::Project;

/// The `webhook_deliveries` event of a reminder posted to Slack.
pub const EVENT: &str = "slack.review_waiting";
/// The host of every Slack incoming webhook URL.
const HOST: &str = "hooks.slack.com";

/// Whether `url` may be a project's Slack incoming webhook: `https://hooks.slack.com/services/...` in production;
/// outside it, anything a project webhook may be.
///
/// # Errors
/// What's wrong with it, for the person setting it.
pub fn check_url(url: &str) -> Result<url::Url, String> {
    let parsed = super::project_webhooks::check_url(url)
        .map_err(|why| why.replace("the webhook URL", "the Slack webhook URL"))?;
    if laravel::config().app.env.is_production() {
        slack_only(&parsed)?;
    }
    Ok(parsed)
}

/// Production's rule: a Slack incoming webhook, `https://hooks.slack.com/services/...`.
fn slack_only(url: &url::Url) -> Result<(), String> {
    if url.scheme() != "https" || url.host_str() != Some(HOST) || !url.path().starts_with("/services/") {
        return Err(
            "the Slack webhook URL must be a Slack incoming webhook, starting with https://hooks.slack.com/services/"
                .into(),
        );
    }
    Ok(())
}

/// A checked change to a project's Slack webhook: `None` leaves it, `Some(None)` removes it, `Some(Some(sealed))` sets
/// it (the URL encrypted).
pub type Change = Option<Option<String>>;

/// Check a change to the project's Slack webhook before anything is saved: an empty string removes it.
///
/// # Errors
/// `Ok(Err(why))` for a URL that won't do; `Err` on an encryption error.
pub fn check(url: Option<&str>) -> laravel::Result<Result<Change, String>> {
    let Some(url) = url.map(str::trim) else { return Ok(Ok(None)) };
    if url.is_empty() {
        return Ok(Ok(Some(None)));
    }
    if let Err(why) = check_url(url) {
        return Ok(Err(why));
    }
    let sealed = laravel::crypt::encrypt_string(url).map_err(|e| laravel::Error::msg(e.to_string()))?;
    Ok(Ok(Some(Some(sealed))))
}

/// Save a change [`check`] passed.
///
/// # Errors
/// On a database error.
pub async fn save(project_id: i64, change: Change) -> laravel::Result<()> {
    let Some(sealed) = change else { return Ok(()) };
    let id = project_id;
    db::query!("UPDATE projects SET slack_webhook_enc = {sealed}, updated_at = now() WHERE id = {id}").update().await?;
    Ok(())
}

/// The URL a project's sealed Slack webhook opens to, `None` when `APP_KEY` no longer opens it (a new key).
#[must_use]
pub fn open(sealed: &str) -> Option<String> {
    laravel::crypt::decrypt_string(sealed).ok()
}

/// The project's Slack webhook for its settings: the URL's last four characters (never the URL) and the last reminder
/// posted. `null` with none.
///
/// # Errors
/// On a database error.
pub async fn settings(project: &Project) -> laravel::Result<serde_json::Value> {
    let Some(sealed) = &project.slack_webhook_enc else { return Ok(serde_json::Value::Null) };
    let tail: String = open(sealed)
        .map(|url| {
            let chars: Vec<char> = url.chars().collect();
            chars[chars.len().saturating_sub(4)..].iter().collect()
        })
        .unwrap_or_default();
    let id = project.id;
    let last = super::project_webhooks::last_delivery(id, EVENT).await?;
    Ok(serde_json::json!({ "url_ends_with": tail, "last_delivery": last }))
}

/// Slack's mrkdwn escapes: `&`, `<` and `>` (a branch named `<!channel>` mustn't ping a channel).
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// What a reminder says in Slack: a line for notifications (`text`), and blocks with the project, pull request or
/// branch, how many changes wait, and a button to the build.
#[must_use]
pub fn message(
    project: &str,
    build_number: i32,
    branch: &str,
    pr_number: Option<i32>,
    changes: i64,
    url: &str,
) -> serde_json::Value {
    let what = if changes == 1 { "1 change waits".to_string() } else { format!("{changes} changes wait") };
    let place = match pr_number {
        Some(pr) => format!("pull request #{pr} ({branch})"),
        None => format!("the {branch} branch"),
    };
    // Slack reads `text` as mrkdwn too
    let text = format!("{}: {what} for review in {}, build #{build_number}", escape(project), escape(&place));
    let line = format!(
        "*{}*: {what} for review in {}, <{}|build #{build_number}>.",
        escape(project),
        escape(&place),
        escape(url)
    );
    serde_json::json!({
        "text": text,
        "blocks": [
            { "type": "section", "text": { "type": "mrkdwn", "text": line } },
            { "type": "actions", "elements": [
                { "type": "button", "text": { "type": "plain_text", "text": "Review the build" }, "url": url },
            ] },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::{message, slack_only};

    #[test]
    fn production_takes_only_slack_incoming_webhooks() {
        let check = |u: &str| slack_only(&url::Url::parse(u).unwrap());
        assert!(check("https://hooks.slack.com/services/T000/B000/XXXX").is_ok());
        for refused in [
            "http://hooks.slack.com/services/T000/B000/XXXX",
            "https://hooks.slack.com.evil.example/services/T000",
            "https://example.com/services/T000",
            "https://hooks.slack.com/workflows/T000",
        ] {
            assert!(check(refused).unwrap_err().contains("hooks.slack.com/services/"), "{refused}");
        }
    }

    #[test]
    fn a_branch_name_cannot_ping_the_channel() {
        let m = message("acme/web", 7, "<!channel>", None, 2, "https://app.visualci.com/acme/web/builds/7");
        let line = m["blocks"][0]["text"]["text"].as_str().unwrap();
        assert!(line.contains("&lt;!channel&gt;") && !line.contains("<!channel>"), "{line}");
        assert_eq!(m["text"], "acme/web: 2 changes wait for review in the &lt;!channel&gt; branch, build #7");
    }
}
