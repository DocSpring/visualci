//! When the CLI tries a request again, and how long it waits.

use std::time::Duration;

/// A storage write worth trying again: too many requests, or the store's own trouble.
pub(super) fn retryable(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
}

/// An API answer worth trying again: too many requests, or a gateway that couldn't reach the server, Cloudflare's
/// 520 to 527 and 530 included (a 522 after 40 s failed a `build create`, 7 Dec 2026; a 525 a snapshot upload, 9 Dec
/// 2026). With a 524 the request may have run:
/// every API call is safe to repeat. A 500 is the server's own error: trying again won't help.
pub(super) fn gateway_retryable(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 502 | 503 | 504 | 520..=527 | 530)
}

/// How long `Retry-After` (in seconds) asks to wait, at most 30 s.
pub(super) fn retry_after(response: &reqwest::blocking::Response) -> Option<Duration> {
    let seconds: u64 = response.headers().get(reqwest::header::RETRY_AFTER)?.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(seconds.min(30)))
}

/// 0.5 s, 1 s, 2 s, 4 s, then 8 s between tries.
pub(super) fn backoff(attempt: u32) -> Duration {
    Duration::from_millis(500 * 2u64.pow((attempt - 1).min(4)))
}

/// `wait` and up to half as long again, at random.
pub(super) fn jitter(wait: Duration) -> Duration {
    use std::hash::{BuildHasher, Hasher};
    let random = std::collections::hash_map::RandomState::new().build_hasher().finish();
    wait + wait.mul_f64((random % 1000) as f64 / 2000.0)
}

/// `, cf-ray 8f0c…-ATL` when Cloudflare answered: the ID its support asks for.
pub(super) fn ray(response: &reqwest::blocking::Response) -> String {
    response
        .headers()
        .get("cf-ray")
        .and_then(|v| v.to_str().ok())
        .map(|r| format!(", cf-ray {}", r.chars().take(64).collect::<String>()))
        .unwrap_or_default()
}
