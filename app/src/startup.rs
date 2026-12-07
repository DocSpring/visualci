//! A long-running process (`serve`, `queue:work`, `schedule:work`) waits for the database before it starts work. A new
//! pod's first seconds can fail to reach Postgres: its name lookups or network may not be ready yet. On 7 Dec 2026 the
//! cluster's only DNS server was on a node dropping packets, and new pods' first connections failed (Sentry
//! VISUALCI-PROD-SERVER-E). So the boot tries `SELECT 1` with a growing wait for up to [`WAIT`], logging each failure as
//! a warning rather than reporting it. A web pod doesn't listen until it answers, so its readiness probe fails and no
//! traffic reaches it meanwhile; a worker takes no job until then. Past [`WAIT`] the boot fails and the pod restarts.

use std::ffi::OsString;
use std::time::Duration;

/// How long a process waits for the database before its boot fails.
pub const WAIT: Duration = Duration::from_secs(30);

/// The first wait between tries; each wait doubles, up to [`MAX_DELAY`].
const FIRST_DELAY: Duration = Duration::from_millis(250);
const MAX_DELAY: Duration = Duration::from_secs(5);

/// Whether these arguments start a long-running process that should wait for the database.
pub fn long_running(args: impl IntoIterator<Item = OsString>) -> bool {
    args.into_iter().skip(1).take(1).any(|a| matches!(a.to_str(), Some("serve" | "queue:work" | "schedule:work")))
}

/// The waits between tries within `within`: 250 ms, 500 ms, 1 s and so on up to 5 s, ending before `within` is up.
#[must_use]
pub fn delays(within: Duration) -> Vec<Duration> {
    let (mut out, mut total, mut delay) = (Vec::new(), Duration::ZERO, FIRST_DELAY);
    while total + delay < within {
        out.push(delay);
        total += delay;
        delay = (delay * 2).min(MAX_DELAY);
    }
    out
}

/// Try `ready` until it works, waiting [`delays`] between tries. Returns the last error when every try failed.
///
/// # Errors
/// The last try's error, once the waits are used up.
pub async fn wait_until<F, Fut>(within: Duration, mut ready: F) -> laravel::Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = laravel::Result<()>>,
{
    for (attempt, delay) in delays(within).into_iter().enumerate() {
        match ready().await {
            Ok(()) => return Ok(()),
            Err(e) => {
                tracing::warn!(attempt = attempt + 1, error = %e, "the database isn't answering yet; trying again");
                tokio::time::sleep(delay).await;
            }
        }
    }
    ready().await
}

/// Wait for the database to answer `SELECT 1`, for up to [`WAIT`].
///
/// # Errors
/// When it hasn't answered by then.
pub async fn wait_for_database() -> laravel::Result<()> {
    wait_until(WAIT, async || laravel::db::query!("SELECT 1").scalar::<i32>().await.map(drop)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_long_running_commands_wait() {
        let args = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(long_running(args(&["visualci-app", "serve"])));
        assert!(long_running(args(&["visualci-app", "queue:work", "--queue=bundles"])));
        assert!(long_running(args(&["visualci-app", "schedule:work"])));
        assert!(!long_running(args(&["visualci-app", "migrate"])));
        assert!(!long_running(args(&["visualci-app", "schedule:run"])));
        assert!(!long_running(args(&["visualci-app", "tinker", "serve"])));
        assert!(!long_running(args(&["visualci-app"])));
    }

    #[test]
    fn the_waits_grow_to_five_seconds_and_end_within_the_limit() {
        let waits = delays(WAIT);
        assert_eq!(waits[..5], [250, 500, 1000, 2000, 4000].map(Duration::from_millis));
        assert!(waits[5..].iter().all(|d| *d == MAX_DELAY));
        assert!(waits.iter().sum::<Duration>() < WAIT);
        assert!(delays(Duration::from_millis(100)).is_empty());
    }
}
