//! The scheduler's database pool. `schedule:run` starts every task due in a minute at once, and each takes a database
//! connection for its locks and its dispatch (the builds sweep holds one while it runs), so a pool smaller than the
//! tasks due together leaves some waiting past the acquire timeout. With a pool of 2, `builds-sweep` waited 5 seconds
//! for its overlap lock and failed (6 Dec 2026, Sentry VISUALCI-PROD-SERVER-D). `schedule:work` and `schedule:run`
//! raise a smaller `DB_MAX_CONNECTIONS` to [`MIN_POOL`]; a test holds [`TASKS_AT_ONCE`] to the schedule.

use laravel::config::database::Database;

/// The most tasks due in the same minute: at midnight, the four every minute, the two every five minutes and the one
/// every ten, the two hourly ones and the two daily ones.
pub const TASKS_AT_ONCE: u32 = 11;

/// Connections beyond the tasks': the scheduler's own reads, and a task that takes two at once.
pub const HEADROOM: u32 = 2;

/// The smallest pool the scheduler runs with.
pub const MIN_POOL: u32 = TASKS_AT_ONCE + HEADROOM;

/// In a process that runs the schedule (`schedule:work` or `schedule:run` among `args`), raises the default
/// connection's pool to [`MIN_POOL`]. Returns the pool it had when it raised it.
pub fn raise(database: &mut Database, args: impl IntoIterator<Item = String>) -> Option<u32> {
    if !args.into_iter().any(|a| a == "schedule:work" || a == "schedule:run") {
        return None;
    }
    let connection = database.connections.get_mut(&database.default)?;
    let had = connection.max_connections;
    (had < MIN_POOL).then(|| {
        connection.max_connections = MIN_POOL;
        had
    })
}
