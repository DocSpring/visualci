//! The scheduler's database pool. `schedule:work` starts a `schedule:run` process every minute, and that process
//! starts the minute's due tasks: at once, unless a task is marked blocking. Each opens database connections as it
//! needs them, for its locks and its dispatch, from a pool that starts empty. With a pool of 2 shared by 4 tasks,
//! `builds-sweep` waited past the 5-second acquire timeout for its overlap lock (6 Dec 2026, Sentry
//! VISUALCI-PROD-SERVER-D, once in 30 days): a slow connect or a stall held both connections, and the tasks had no
//! spare one.
//!
//! So the tasks that dispatch a job are blocking: they run one after another, each a moment. Beside them run the
//! builds sweep, every minute (it can take minutes, so it holds nothing up), and at most one daily task: the projects
//! purge in this process, or a command in a process of its own, which takes a connection here only for its locks.
//! `schedule:run` raises a smaller `DB_MAX_CONNECTIONS` to [`MIN_POOL`], a ceiling: the pool opens only what it uses.
//! It also waits longer for a connection than the web does ([`ACQUIRE_TIMEOUT`]), and so does `queue:work`.
//! `tests/scheduler_pool.rs` holds the schedule to this.

use std::ffi::OsString;

use laravel::config::database::Database;

/// The blocking tasks, one at a time: a lock and a dispatch at once.
pub const SERIAL: u32 = 2;

/// The tasks beside them: the builds sweep's queries (one at a time), and the one daily task's queries and lock.
pub const ALONGSIDE: u32 = 3;

/// A connection beyond those: the run's own reads, and its cache prune.
pub const HEADROOM: u32 = 1;

/// The smallest pool `schedule:run` runs with.
pub const MIN_POOL: u32 = SERIAL + ALONGSIDE + HEADROOM;

/// How long `schedule:run` waits for a connection. Its pool starts empty every minute, so each run connects afresh,
/// and a connect that stalls (around a rollout, when every process reconnects) ran past the web's 5 seconds: the
/// minute's task failed with "pool timed out" at hh:mm:05 (Sentry VISUALCI-PROD-SERVER-D, 8 Dec 2026: 09:55 and 15:54
/// at rollouts, 17:49 without). Nobody waits on a scheduled task, and each runs without overlapping, so it waits.
/// A worker (`queue:work`) waits as long. Its idle connections close, so a job connects afresh too: on 17 Dec 2026 at
/// 11:00 the hourly forge sync failed the same way on a worker while Postgres had 20 of 150 connections and nothing
/// waiting, and the job's heartbeat push just after it took 1.75 s (Sentry VISUALCI-PROD-SERVER-X). Nobody waits on a
/// queued job either: the web keeps its short wait, which answers a burst with a 503 at once.
pub const ACQUIRE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// In a `schedule:run` process (`args`), raises the default connection's pool to [`MIN_POOL`] and its wait for a
/// connection to [`ACQUIRE_TIMEOUT`], each when lower; in a `queue:work` process, only the wait. Returns the pool it
/// had when it raised it.
pub fn raise(database: &mut Database, args: impl IntoIterator<Item = OsString>) -> Option<u32> {
    let args: Vec<OsString> = args.into_iter().collect();
    let scheduler = args.iter().any(|a| a == "schedule:run");
    if !scheduler && !args.iter().any(|a| a == "queue:work") {
        return None;
    }
    let connection = database.connections.get_mut(&database.default)?;
    if *connection.acquire_timeout < ACQUIRE_TIMEOUT {
        connection.acquire_timeout = ACQUIRE_TIMEOUT.into();
    }
    if !scheduler {
        return None;
    }
    let had = connection.max_connections;
    (had < MIN_POOL).then(|| {
        connection.max_connections = MIN_POOL;
        had
    })
}
