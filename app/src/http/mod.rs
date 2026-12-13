//! HTTP handlers.

pub mod api;
pub mod app_head;
pub mod app_shell;
pub mod assets;
pub mod badges;
pub mod cigen_store;
pub mod gallery;
pub mod hosts;
pub mod live;
pub mod panel;
pub mod renderer;
pub mod renderer_port;
pub mod status;
pub mod ui;

/// Whether a request failed because every pooled database connection was in use for `VISUALCI_DB_ACQUIRE_TIMEOUT`: the
/// answer is a 503 with Retry-After, so clients (the CLI retries) back off instead of piling on.
/// The timeout counts wherever the error's chain holds it: the error itself, or the cause of another (a query helper or
/// a transaction that wraps it), so it's never a 500.
#[must_use]
pub fn busy(e: &laravel::Error) -> bool {
    use laravel::db::sqlx::Error as Sqlx;
    matches!(e.downcast_ref::<Sqlx>(), Some(Sqlx::PoolTimedOut))
        || e.chain().any(|cause| matches!(cause.downcast_ref::<Sqlx>(), Some(Sqlx::PoolTimedOut)))
}

#[cfg(test)]
mod tests {
    use laravel::db::sqlx::Error as Sqlx;

    /// An error that carries another as its cause, as a helper wrapping a database error does.
    #[derive(Debug)]
    struct Wrapped(Sqlx);

    impl std::fmt::Display for Wrapped {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("loading the build failed")
        }
    }

    impl std::error::Error for Wrapped {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn a_pool_timeout_is_busy_wherever_the_error_holds_it() {
        assert!(super::busy(&laravel::Error::from(Sqlx::PoolTimedOut)));
        assert!(super::busy(&laravel::Error::from(Sqlx::PoolTimedOut).context("finalizing")), "under context");
        assert!(super::busy(&laravel::Error::from(Wrapped(Sqlx::PoolTimedOut))), "as another error's cause");
        assert!(!super::busy(&laravel::Error::from(Wrapped(Sqlx::RowNotFound))), "another database error");
        assert!(!super::busy(&laravel::Error::msg("pool timed out")), "only the error itself, not its words");
    }
}

/// How long a client should wait before retrying a 503, in seconds.
pub const RETRY_AFTER_SECONDS: u32 = 5;
pub mod body_deadline;
pub mod compress;
pub mod security;
pub mod server_timing;
