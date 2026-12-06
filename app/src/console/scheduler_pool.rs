//! The scheduler's database pool. `schedule:work` starts a `schedule:run` process every minute, and that process
//! starts the minute's due tasks: at once, unless a task is marked blocking. Each opens database connections as it
//! needs them, for its locks and its dispatch, from a pool that starts empty. With a pool of 2 shared by 4 tasks,
//! `builds-sweep` waited past the 5-second acquire timeout for its overlap lock (6 Dec 2026, Sentry
//! VISUALCI-PROD-SERVER-D, once in 30 days): a slow connect or a stall held both connections, and the tasks had no
//! spare one.
//!
//! So the tasks that dispatch a job, and the builds sweep, are blocking: they run one after another, each a moment
//! (a slow sweep delays the tasks after it in that minute). Only the daily tasks run beside them, never two in one
//! minute: the projects purge in this process, and the commands each in a process of their own, taking a connection
//! here only for their locks. `schedule:run` raises a smaller `DB_MAX_CONNECTIONS` to [`MIN_POOL`], a ceiling: the
//! pool opens only what it uses. `tests/scheduler_pool.rs` holds the schedule to this.

use std::ffi::OsString;

use laravel::config::database::Database;

/// The blocking tasks, one at a time: a lock and a dispatch at once.
pub const SERIAL: u32 = 2;

/// The one daily task beside them: the projects purge's queries and its lock, or a command's lock.
pub const ALONGSIDE: u32 = 2;

/// Connections beyond those: the run's own reads, and its cache prune.
pub const HEADROOM: u32 = 2;

/// The smallest pool `schedule:run` runs with.
pub const MIN_POOL: u32 = SERIAL + ALONGSIDE + HEADROOM;

/// In a `schedule:run` process (`args`), raises the default connection's pool to [`MIN_POOL`]. Returns the pool it
/// had when it raised it.
pub fn raise(database: &mut Database, args: impl IntoIterator<Item = OsString>) -> Option<u32> {
    if !args.into_iter().any(|a| a == "schedule:run") {
        return None;
    }
    let connection = database.connections.get_mut(&database.default)?;
    let had = connection.max_connections;
    (had < MIN_POOL).then(|| {
        connection.max_connections = MIN_POOL;
        had
    })
}
