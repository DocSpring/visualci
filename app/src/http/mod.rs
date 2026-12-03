//! HTTP handlers.

pub mod api;
pub mod app_shell;
pub mod gallery;
pub mod hosts;
pub mod live;
pub mod renderer;
pub mod status;
pub mod ui;

/// Whether a request failed because every pooled database connection was in use for `VISUALCI_DB_ACQUIRE_TIMEOUT`: the
/// answer is a 503 with Retry-After, so clients (the CLI retries) back off instead of piling on.
#[must_use]
pub fn busy(e: &laravel::Error) -> bool {
    matches!(e.downcast_ref::<laravel::db::sqlx::Error>(), Some(laravel::db::sqlx::Error::PoolTimedOut))
}

/// How long a client should wait before retrying a 503, in seconds.
pub const RETRY_AFTER_SECONDS: u32 = 5;
pub mod security;
