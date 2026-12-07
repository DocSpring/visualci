//! Storage errors: a plain failure, or the store out of reach ([`StoreUnavailable`]), which work retries later.

/// A storage error, as a message.
pub(super) fn error(message: impl Into<String>) -> laravel::Error {
    laravel::Error::msg(message)
}

/// The store out of reach or failing, still, after its tries ([`super::retry`]): a timeout, a dropped connection, or a
/// 429 or 5xx. Not the blob's fault, so work that meets it is tried again later instead of failing for good
/// (`domain::outage::out_of_reach`): R2 answered a comparison's read with HTTP 500 five times during a Cloudflare
/// incident (7 Dec 2026), and the snapshot failed.
#[derive(Debug)]
pub struct StoreUnavailable(pub String);

impl std::fmt::Display for StoreUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreUnavailable {}

pub(crate) fn unavailable(message: impl Into<String>) -> laravel::Error {
    laravel::Error::from(StoreUnavailable(message.into()))
}

/// An answer that isn't a success: [`StoreUnavailable`] when the store was busy or failing, else a plain error.
pub(super) fn refused(status: reqwest::StatusCode, message: String) -> laravel::Error {
    if super::retry::busy(status) { unavailable(message) } else { error(message) }
}
