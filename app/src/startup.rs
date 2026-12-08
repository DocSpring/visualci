//! A long-running process (`serve`, `queue:work`, `schedule:work`) waits for the database before it starts work. A new
//! pod's first seconds can fail to reach Postgres: its name lookups or network may not be ready yet. On 7 Dec 2026 the
//! cluster's only DNS server was on a node dropping packets, and new pods' first connections failed (Sentry
//! VISUALCI-PROD-SERVER-E). So the boot tries `SELECT 1` with a growing wait for up to [`WAIT`], logging each failure as
//! a warning rather than reporting it. Each try gets only the time that's left, so a connection that hangs (packet loss)
//! rather than failing fast can't stretch the wait past [`WAIT`], and the failure is logged before the web pod's liveness
//! probe (about 70 seconds) would kill it. A web pod doesn't listen until it answers, so its readiness probe fails and
//! no traffic reaches it meanwhile; a worker takes no job until then. Past [`WAIT`] the boot fails and the pod restarts.

use std::ffi::OsString;
use std::time::Duration;
use tokio::time::Instant;

/// How long a process waits for the database before its boot fails.
pub const WAIT: Duration = Duration::from_secs(30);

/// The first wait between tries; each wait doubles, up to [`MAX_DELAY`].
const FIRST_DELAY: Duration = Duration::from_millis(250);
const MAX_DELAY: Duration = Duration::from_secs(5);

/// Whether these arguments start a long-running process that should wait for the database. The command is the first
/// argument after the console's global options (`-v`, `-q`, `-n` and their long forms); none, or an option, starts
/// `serve`, as Laravel does (`default_to_serve`).
pub fn long_running(args: impl IntoIterator<Item = OsString>) -> bool {
    let mut args = args.into_iter().skip(1).skip_while(global_option);
    match args.next() {
        None => true,
        Some(a) => match a.to_str() {
            Some("serve" | "queue:work" | "schedule:work") => true,
            Some(a) => a.starts_with('-') && !matches!(a, "-h" | "--help" | "-V" | "--version"),
            None => false,
        },
    }
}

/// Whether these arguments start the web server (`serve`, or no command, as [`long_running`] reads them).
pub fn serving(args: impl IntoIterator<Item = OsString>) -> bool {
    let args: Vec<OsString> = args.into_iter().collect();
    let command = args.iter().skip(1).find(|a| !global_option(a)).and_then(|a| a.to_str());
    long_running(args.clone()) && !matches!(command, Some("queue:work" | "schedule:work"))
}

/// Laravel's global console options: `--verbose`, `--quiet`, `--no-interaction`, or short flags made of `v`, `q`
/// and `n` (`-vv`). Laravel's own check isn't public.
fn global_option(argument: &OsString) -> bool {
    match argument.to_str() {
        Some(a) if a.starts_with("--") => matches!(a, "--verbose" | "--quiet" | "--no-interaction"),
        Some(a) => a
            .strip_prefix('-')
            .is_some_and(|flags| !flags.is_empty() && flags.chars().all(|f| matches!(f, 'v' | 'q' | 'n'))),
        None => false,
    }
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

/// Try `ready` until it works, waiting [`delays`] between tries, all within `within`: each try gets only the time
/// that's left, and one still running at the end fails.
///
/// # Errors
/// The last try's error, or a timeout, once `within` is up.
pub async fn wait_until<F, Fut>(within: Duration, mut ready: F) -> laravel::Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = laravel::Result<()>>,
{
    let deadline = Instant::now() + within;
    let mut delays = delays(within).into_iter();
    for attempt in 1.. {
        let error = match tokio::time::timeout_at(deadline, ready()).await {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(e)) => e,
            Err(_) => return Err(laravel::Error::msg(format!("the database didn't answer within {within:?}"))),
        };
        match delays.next().filter(|delay| Instant::now() + *delay < deadline) {
            Some(delay) => {
                tracing::warn!(attempt, error = %error, "the database isn't answering yet; trying again");
                tokio::time::sleep(delay).await;
            }
            None => return Err(error),
        }
    }
    unreachable!("the attempts never run out")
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
        assert!(long_running(args(&["visualci-app"])));
        assert!(long_running(args(&["visualci-app", "-v", "serve"])));
        assert!(long_running(args(&["visualci-app", "--quiet", "-vv", "queue:work"])));
        assert!(long_running(args(&["visualci-app", "--port=8000"])));
        assert!(!long_running(args(&["visualci-app", "-n", "migrate"])));
        assert!(!long_running(args(&["visualci-app", "--help"])));
        assert!(!long_running(args(&["visualci-app", "-V"])));
        assert!(serving(args(&["visualci-app", "serve"])));
        assert!(serving(args(&["visualci-app", "-v", "--port=8000"])));
        assert!(!serving(args(&["visualci-app", "-v", "queue:work"])));
        assert!(!serving(args(&["visualci-app", "schedule:work"])));
        assert!(!serving(args(&["visualci-app", "migrate"])));
    }

    #[test]
    fn the_waits_grow_to_five_seconds_and_end_within_the_limit() {
        let waits = delays(WAIT);
        assert_eq!(waits[..5], [250, 500, 1000, 2000, 4000].map(Duration::from_millis));
        assert!(waits[5..].iter().all(|d| *d == MAX_DELAY));
        assert!(waits.iter().sum::<Duration>() < WAIT);
        assert!(delays(Duration::from_millis(100)).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_hanging_try_ends_the_wait_on_time() {
        let started = Instant::now();
        let result = wait_until(WAIT, async || std::future::pending::<laravel::Result<()>>().await).await;
        assert!(result.is_err());
        assert_eq!(started.elapsed(), WAIT);
    }

    #[tokio::test(start_paused = true)]
    async fn failing_tries_end_within_the_limit_and_a_later_answer_is_taken() {
        let started = Instant::now();
        let tries = std::cell::Cell::new(0);
        let failing = wait_until(WAIT, async || {
            tries.set(tries.get() + 1);
            Err(laravel::Error::msg("refused"))
        })
        .await;
        assert!(failing.is_err());
        assert!(started.elapsed() < WAIT);
        assert!(tries.get() > 5);

        tries.set(0);
        let answered = wait_until(WAIT, async || {
            tries.set(tries.get() + 1);
            if tries.get() < 3 { Err(laravel::Error::msg("refused")) } else { Ok(()) }
        })
        .await;
        assert!(answered.is_ok());
        assert_eq!(tries.get(), 3);
    }
}
