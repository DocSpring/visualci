//! The database connection's settings (`config::install`).

/// A safe `application_name`: letters, digits, dashes and underscores, at most 63 characters; anything else is ignored.
pub(super) fn application_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && name.len() <= 63 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .then(|| name.to_string())
}

/// The database URL with sqlx's prepared-statement cache off (`statement-cache-capacity=0`). Migrations run before the
/// rollout, so the previous release serves against the new schema for a few seconds: a statement it prepared for
/// `SELECT builds.*` before a migration added a column fails with "cached plan must not change result type" (SQLSTATE
/// 0A000) until its connection is replaced (4 Dec 2026, #178's rollout: build creates answered 500). Without the cache,
/// every query is planned against the schema as it is. A URL that sets the capacity itself keeps it.
#[must_use]
pub fn without_statement_cache(url: &str) -> String {
    if url.is_empty() || url.contains("statement-cache-capacity=") {
        return url.to_string();
    }
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}statement-cache-capacity=0")
}

/// The database connection's pool: a short wait for a pooled connection (`VISUALCI_DB_ACQUIRE_TIMEOUT`), so a burst of
/// CI builds that takes every connection answers 503 with Retry-After at once (`http::busy`) rather than holding each
/// request for the framework's default 30 seconds while the queue grows (today's server hung on 3 Dec 2026,
/// 16:02-16:07 UTC), and the processes' names in Postgres (`VISUALCI_DB_APPLICATION_NAME`).
pub(super) fn tune_database(database: &mut laravel::config::database::Database, network: &super::Network) {
    let default = database.default.clone();
    let Some(connection) = database.connections.remove(&default) else { return };
    let seconds = i64::try_from(network.db_acquire_timeout).unwrap_or(5);
    let mut connection = connection.acquire_timeout(laravel::time::SignedDuration::from_secs(seconds));
    if let laravel::config::database::Source::Url(url) = &mut connection.source {
        *url = without_statement_cache(url);
    }
    if let Some(name) = network.db_application_name.as_deref().and_then(application_name) {
        connection =
            connection.initialize(laravel::db::sqlx::AssertSqlSafe(format!("SET application_name = '{name}'")));
    }
    database.connections.insert(default, connection);
}
