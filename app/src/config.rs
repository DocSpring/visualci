//! The app's own configuration sections, read from the environment.

use laravel::config::Section;

/// S3-compatible blob storage: R2 in production, RustFS or MinIO in development and CI. Every setting is required:
/// the app doesn't start without them, so production never falls back to a development store or its credentials.
#[derive(Clone, Debug, Section)]
pub struct Storage {
    /// Such as `https://<account>.r2.cloudflarestorage.com`, or `http://127.0.0.1:59000`.
    #[env("S3_ENDPOINT", required)]
    pub endpoint: String,
    /// The endpoint clients upload to, when it differs from the one the server uses (a cluster-internal store).
    #[env("S3_PUBLIC_ENDPOINT")]
    pub public_endpoint: Option<String>,
    #[env("S3_BUCKET", required)]
    pub bucket: String,
    #[env("S3_REGION", default = "auto")]
    pub region: String,
    #[env("S3_ACCESS_KEY_ID", required)]
    pub access_key_id: String,
    #[env("S3_SECRET_ACCESS_KEY", required)]
    pub secret_access_key: String,
}

/// The renderers' API (`/internal/renderer`): the shared token renderers claim work with, the metrics scraper's own
/// token, and the renderer image's version, part of every render's cache key.
#[derive(Clone, Debug, Section)]
pub struct Renderer {
    /// Required: without it, nobody could claim renders, and an empty token would match nothing anyway.
    #[env("RENDERER_TOKEN", required)]
    pub token: String,
    /// The renderer version documents are drawn with: part of the render cache key, and what a renderer's claim must
    /// match exactly. Required: the app doesn't start without it.
    #[env("RENDERER_VERSION", required)]
    pub version: String,
    /// Empty turns the metrics endpoint off (no token matches it).
    #[env("METRICS_TOKEN", default = "")]
    pub metrics_token: String,
}

/// Cloudflare, for purging public gallery URLs after a change (`jobs::purge_gallery`). Empty in development: nothing is
/// purged.
#[derive(Clone, Debug, Section)]
pub struct Cloudflare {
    #[env("VISUALCI_CLOUDFLARE_ZONE_ID", default = "")]
    pub zone_id: String,
    #[env("VISUALCI_CLOUDFLARE_PURGE_TOKEN", default = "")]
    pub purge_token: String,
}

/// The public gallery (`http::gallery`).
#[derive(Clone, Debug, Section)]
pub struct Gallery {
    /// The most gallery credits one project is charged in a day: images past it are served free.
    #[env("VISUALCI_GALLERY_DAILY_CREDITS", default = 50_000)]
    pub daily_credits: i64,
}

/// The proxies in front of the app whose `X-Forwarded-For` is believed (`TRUSTED_PROXIES`, comma-separated; the
/// cluster's network by default). Behind them, a request's address is the nearest one that isn't a trusted proxy:
/// Cloudflare's edge, or a client that reached the ingress directly.
#[must_use]
pub fn trusted_proxies() -> Vec<String> {
    std::env::var("TRUSTED_PROXIES")
        .unwrap_or_else(|_| "10.0.0.0/8".to_string())
        .split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// A safe `application_name`: letters, digits, dashes and underscores, at most 63 characters; anything else is ignored.
fn application_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && name.len() <= 63 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .then(|| name.to_string())
}

/// The database: `Database::from_env` (`DATABASE_URL`, `DB_MAX_CONNECTIONS`, default 10 per process), with a short wait
/// for a pooled connection (`DB_ACQUIRE_TIMEOUT`, seconds, default 5). A burst of CI builds that takes every
/// connection then answers 503 with Retry-After at once (`http::busy`), rather than holding each request for the
/// framework's default 30 seconds while the queue grows (today's server hung on 3 Dec 2026, 16:02-16:07 UTC).
#[laravel::config::section]
fn database(env: &laravel::config::Env) -> laravel::config::database::Database {
    let mut database = laravel::config::database::Database::from_env(env);
    let seconds: u64 = env.get("DB_ACQUIRE_TIMEOUT").unwrap_or(5);
    let default = database.default.clone();
    if let Some(connection) = database.connections.remove(&default) {
        let seconds = i64::try_from(seconds).unwrap_or(5);
        let mut connection = connection.acquire_timeout(laravel::time::SignedDuration::from_secs(seconds));
        // Which process a connection belongs to, in Postgres's metrics and pg_stat_activity (`visualci-web`,
        // `visualci-worker`, `visualci-scheduler`). The deploy sets it beside the URL from the database's Secret.
        if let Some(name) = env.get::<String>("DB_APPLICATION_NAME").and_then(|n| application_name(&n)) {
            connection =
                connection.initialize(laravel::db::sqlx::AssertSqlSafe(format!("SET application_name = '{name}'")));
        }
        database.connections.insert(default, connection);
    }
    database
}

#[cfg(test)]
mod tests {
    use super::application_name;

    #[test]
    fn an_application_name_is_used_only_when_it_is_safe() {
        assert_eq!(application_name(" visualci-web ").as_deref(), Some("visualci-web"));
        assert_eq!(application_name("visualci_worker").as_deref(), Some("visualci_worker"));
        assert_eq!(application_name(""), None);
        assert_eq!(application_name("web'; DROP TABLE x; --"), None);
        assert_eq!(application_name(&"a".repeat(64)), None);
    }
}
