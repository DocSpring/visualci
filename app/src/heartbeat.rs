//! Scheduled work pushes its result to a Gatus external endpoint when one is configured (`<PREFIX>_URL` and
//! `<PREFIX>_TOKEN`, such as `VISUALCI_EMAILS_HEARTBEAT_URL`), so a run that failed, or no run at all, alerts. Ported
//! from today's server.

use laravel::http::client;

/// Push a run's result. A failed push only logs: Gatus alerts on the missing heartbeat instead.
pub async fn push(prefix: &str, result: Result<(), String>) {
    let Ok(url) = std::env::var(format!("{prefix}_URL")) else { return };
    if url.is_empty() {
        return;
    }
    let token = std::env::var(format!("{prefix}_TOKEN")).unwrap_or_default();
    let (success, error) = match result {
        Ok(()) => ("true", String::new()),
        Err(e) => ("false", e),
    };
    let sent = client::post(url).token(token).query([("success", success), ("error", error.as_str())]).await;
    match sent {
        Ok(response) if response.successful() => {}
        Ok(response) => tracing::warn!(prefix, status = %response.status(), "heartbeat refused"),
        Err(e) => tracing::warn!(prefix, error = %e, "heartbeat failed"),
    }
}
