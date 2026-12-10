//! Errors that mean the database (or the object store: [`store_unavailable`]) was out of reach for a moment, not that
//! the work was wrong: a connection refused, dropped or timed out, or Postgres shutting down or starting up (a restart
//! or a failover). Work that meets one is tried again rather than recorded as failed: a build's run goes back to the
//! queue with its snapshots as they were (`processing`, which clears its run's mark once the database is back:
//! [`when_back`]), and a render's check is left for the renders sweep (`jobs::finish_render`). Postgres's planned
//! restart (6 Dec 2026, 21:22 to 21:24) failed four of a build's comparisons for good, saying "couldn't connect to
//! database".

use laravel::db::sqlx::Error as Sqlx;

/// SQLSTATEs of a database that's going away or not there yet, as `laravel::db::is_lost_connection` counts them: class
/// 08 (connection exceptions), a primary demoted to read-only by a failover (`25006`), and Postgres shutting down or
/// not accepting connections yet (`57P01` to `57P03`, idle timeouts `25P03` and `57P05`).
fn gone(code: &str) -> bool {
    code.starts_with("08") || matches!(code, "25006" | "25P03" | "57P01" | "57P02" | "57P03" | "57P05")
}

fn unavailable(e: &Sqlx) -> bool {
    match e {
        Sqlx::Io(_) | Sqlx::PoolTimedOut | Sqlx::PoolClosed | Sqlx::WorkerCrashed => true,
        Sqlx::Database(db) => db.code().is_some_and(|code| gone(&code)),
        _ => false,
    }
}

/// Whether `e`, or any error in its chain (a query helper's or a transaction's wrapping), is the database being out of
/// reach: the framework's lost connections (`laravel::db::is_lost_connection`, its proxies' messages too), and a
/// connection refused or not got in time.
#[must_use]
pub fn database_unavailable(e: &laravel::Error) -> bool {
    laravel::db::is_lost_connection(e)
        || e.downcast_ref::<Sqlx>().is_some_and(unavailable)
        || e.chain().any(|c| c.downcast_ref::<Sqlx>().is_some_and(unavailable))
}

/// Whether `e`, or any error in its chain, is the object store out of reach or failing after its own tries
/// ([`crate::storage::errors::StoreUnavailable`]): R2's 500s during a Cloudflare incident (7 Dec 2026) failed a
/// comparison for good.
#[must_use]
pub fn store_unavailable(e: &laravel::Error) -> bool {
    e.chain().any(|c| c.is::<crate::storage::errors::StoreUnavailable>())
}

/// Whether `e`, or any error in its chain, is Postgres cancelling a statement or transaction for a deadlock (`40P01`)
/// or a serialization failure (`40001`): two writers took the same rows' locks in different orders. Neither says the
/// work was wrong, and running it again succeeds ([`retry_contended`]).
#[must_use]
pub fn contended(e: &laravel::Error) -> bool {
    let cancelled =
        |e: &Sqlx| matches!(e, Sqlx::Database(db) if db.code().is_some_and(|c| c == "40P01" || c == "40001"));
    e.downcast_ref::<Sqlx>().is_some_and(cancelled)
        || e.chain().any(|c| c.downcast_ref::<Sqlx>().is_some_and(cancelled))
}

/// Either: the database ([`database_unavailable`]) or the object store ([`store_unavailable`]) out of reach, or the
/// database still cancelling the work for contention after [`retry_contended`]'s tries. Work that meets one is tried
/// again later rather than recorded as failed: none of them is the customer's fault.
#[must_use]
pub fn out_of_reach(e: &laravel::Error) -> bool {
    database_unavailable(e) || store_unavailable(e) || contended(e)
}

/// Why a build failed as a whole, as the build says it: a database error is VisualCI's, as [`super::compare::failure_message`] says
/// for a snapshot.
#[must_use]
pub fn build_failure_message(e: &laravel::Error) -> String {
    if e.chain().any(|c| c.is::<laravel::db::sqlx::Error>()) {
        format!("VisualCI's server failed to process this build, not your test: {e}")
    } else {
        e.to_string()
    }
}

/// How many times [`retry_contended`] runs its work, counting the first.
pub const CONTENDED_ATTEMPTS: u32 = 5;

/// Run `attempt` again while it fails for contention ([`contended`]), up to [`CONTENDED_ATTEMPTS`] times, after a pause
/// that grows with each try and is jittered, so the writers that collided don't collide again. Only for work that's
/// safe to run again from the start and isn't inside a transaction of its caller's (a deadlock aborts the whole
/// transaction).
///
/// # Errors
/// The last attempt's error.
pub async fn retry_contended<T, F, Fut>(mut attempt: F) -> laravel::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = laravel::Result<T>>,
{
    let mut tries = 1;
    loop {
        match attempt().await {
            Err(e) if contended(&e) && tries < CONTENDED_ATTEMPTS => {
                tracing::info!(error = %e, tries, "a write met another's locks; trying again");
                tokio::time::sleep(contended_pause(tries)).await;
                tries += 1;
            }
            done => return done,
        }
    }
}

/// The pause before try `tries + 1`: a random time up to 50 ms, doubled for each try before.
fn contended_pause(tries: u32) -> std::time::Duration {
    use std::hash::BuildHasher;
    let random = std::collections::hash_map::RandomState::new().hash_one(tries);
    let cap = 50_u64 << tries.saturating_sub(1).min(4);
    std::time::Duration::from_millis(10 + random % cap)
}

/// How long [`when_back`] waits for the database: longer than a restart or a failover (two minutes on 6 Dec 2026).
pub const WAIT_SECONDS: u64 = 300;

/// Run `attempt` until it succeeds, or fails otherwise than with the database out of reach, or until
/// [`WAIT_SECONDS`] have passed: from a quarter of a second between tries, doubling to two seconds, so work waiting
/// on it goes on soon after the database is back.
///
/// # Errors
/// The last attempt's error.
pub async fn when_back<T, F, Fut>(mut attempt: F) -> laravel::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = laravel::Result<T>>,
{
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(WAIT_SECONDS);
    let mut pause = std::time::Duration::from_millis(250);
    loop {
        match attempt().await {
            Err(e) if database_unavailable(&e) && tokio::time::Instant::now() + pause < deadline => {
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(std::time::Duration::from_secs(2));
            }
            done => return done,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Error as Io, ErrorKind};

    use super::*;

    /// An error that carries another as its cause, as a helper wrapping a database error does.
    #[derive(Debug)]
    struct Wrapped(Sqlx);

    impl std::fmt::Display for Wrapped {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("couldn't connect to database `pgsql`")
        }
    }

    impl std::error::Error for Wrapped {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn a_database_out_of_reach_is_unavailable_wherever_the_error_holds_it() {
        let refused = || Sqlx::Io(Io::from(ErrorKind::ConnectionRefused));
        assert!(database_unavailable(&laravel::Error::from(refused())));
        assert!(database_unavailable(&laravel::Error::from(Wrapped(refused()))), "as another error's cause");
        assert!(database_unavailable(&laravel::Error::from(Sqlx::PoolTimedOut).context("comparing")), "under context");
        let reset = Sqlx::Io(Io::from(ErrorKind::ConnectionReset));
        assert!(database_unavailable(&laravel::Error::from(reset)), "a dropped connection");
        assert!(database_unavailable(&laravel::Error::from(Sqlx::PoolClosed)));
        for code in ["57P01", "57P02", "57P03", "57P05", "08006", "08001", "25006"] {
            assert!(gone(code), "{code}");
        }
        for code in ["23505", "40001", "42P01", "57014", "28P01"] {
            assert!(!gone(code), "{code}: the query's own error");
        }
        assert!(!database_unavailable(&laravel::Error::from(Sqlx::RowNotFound)), "another database error");
        assert!(!database_unavailable(&laravel::Error::msg("couldn't connect to database")), "not its words");
    }

    #[test]
    fn contention_pauses_grow_and_stay_short() {
        for tries in 1..CONTENDED_ATTEMPTS {
            let pause = contended_pause(tries);
            assert!(pause >= std::time::Duration::from_millis(10), "{tries}: {pause:?}");
            assert!(pause < std::time::Duration::from_millis(10 + (50 << (tries - 1))), "{tries}: {pause:?}");
        }
    }
}
