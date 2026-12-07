//! Requests to the object store, tried again when it's busy: R2 and S3 answer 429 Too Many Requests or 503 Slow Down
//! when requests come faster than they take, and a connection can time out or drop. A failed read or write fails the
//! snapshot it was for (7 Dec 2026: visualcihq/vtkjs build #3 failed 2 of 138 snapshots on "storing blob …: HTTP 429",
//! and its pull request's check with them). Each request is tried at most [`TRIES`] times, waiting longer each time
//! with jitter so many waiting requests don't come back at once, or as long as the store's `Retry-After` says (up to
//! [`LONGEST_WAIT`]).

use std::hash::{BuildHasher, Hasher};
use std::time::Duration;

/// The most times a request is sent.
pub const TRIES: u32 = 5;
/// The wait after the first failure, doubled after each, and the longest wait.
const FIRST_WAIT: Duration = Duration::from_millis(250);
pub const LONGEST_WAIT: Duration = Duration::from_secs(4);

/// Whether the store's answer says to try again: busy, or failing for a moment.
pub(crate) fn busy(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 429 | 500 | 502 | 503 | 504)
}

/// Whether a request that got no answer is worth sending again: it timed out, or the connection failed or dropped.
fn dropped(e: &reqwest::Error) -> bool {
    e.is_timeout() || e.is_connect() || e.is_request() || e.is_body()
}

/// A random fraction of `of`: [`std::collections::hash_map::RandomState`] is seeded afresh each time.
fn jitter(of: Duration) -> Duration {
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u8(0);
    of.mul_f64((h.finish() % 1000) as f64 / 1000.0)
}

/// How long to wait before try `after + 1`: the store's `Retry-After` (in seconds) when it gave one, else a doubling
/// wait with up to half again of jitter; never more than [`LONGEST_WAIT`].
fn wait(after: u32, retry_after: Option<Duration>) -> Duration {
    let backoff = FIRST_WAIT.saturating_mul(1 << after.saturating_sub(1).min(16));
    retry_after.unwrap_or_else(|| backoff + jitter(backoff / 2)).min(LONGEST_WAIT)
}

fn retry_after(response: &reqwest::Response) -> Option<Duration> {
    let seconds: u64 = response.headers().get("retry-after")?.to_str().ok()?.trim().parse().ok()?;
    Some(Duration::from_secs(seconds))
}

/// Send the request `request` makes, again when the store is busy or the request got no answer, at most [`TRIES`]
/// times. The last answer (busy or not) or error is returned.
///
/// # Errors
/// When the last try got no answer.
pub async fn send(request: impl Fn() -> reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    let mut tried = 1;
    loop {
        let pause = match request().send().await {
            Ok(response) if busy(response.status()) && tried < TRIES => wait(tried, retry_after(&response)),
            Err(e) if dropped(&e) && tried < TRIES => wait(tried, None),
            sent => return sent,
        };
        tracing::info!(tried, wait_ms = pause.as_millis() as u64, "the object store is busy; trying again");
        tokio::time::sleep(pause).await;
        tried += 1;
    }
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
