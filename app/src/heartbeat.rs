//! Scheduled commands push their result to a Gatus external endpoint when one is configured (`<PREFIX>_URL` and
//! `<PREFIX>_TOKEN`, such as `VISUALCI_RETENTION_HEARTBEAT_URL`), so a run that failed or never ran alerts.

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
    // A client per push: one held across the application's runtimes breaks.
    let sent = reqwest::Client::new()
        .post(&url)
        .bearer_auth(token)
        .query(&[("success", success), ("error", error.as_str())])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status);
    if let Err(e) = sent {
        tracing::warn!(error = %e, prefix, "heartbeat failed");
    }
}
