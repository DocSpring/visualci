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

/// Cloudflare's published edge ranges (https://www.cloudflare.com/ips/), for [`Gallery::cloudflare_ip_ranges`].
pub const CLOUDFLARE_IP_RANGES: &str = "173.245.48.0/20,103.21.244.0/22,103.22.200.0/22,103.31.4.0/22,141.101.64.0/18,\
108.162.192.0/18,190.93.240.0/20,188.114.96.0/20,197.234.240.0/22,198.41.128.0/17,162.158.0.0/15,104.16.0.0/13,\
104.24.0.0/14,172.64.0.0/13,131.0.72.0/22,2400:cb00::/32,2606:4700::/32,2803:f800::/32,2405:b500::/32,2405:8100::/32,\
2a06:98c0::/29,2c0f:f248::/32";

/// The public gallery (`http::gallery`).
#[derive(Clone, Debug, Section)]
pub struct Gallery {
    /// The networks whose `cf-connecting-ip` header is believed: Cloudflare's edge, comma-separated. A request from
    /// anywhere else is limited by its own address, so a client can't rotate the header to dodge the rate limit.
    #[env("VISUALCI_CLOUDFLARE_IP_RANGES", default = "")]
    pub cloudflare_ip_ranges: String,
    /// The most gallery credits one project is charged in a day: images past it are served free.
    #[env("VISUALCI_GALLERY_DAILY_CREDITS", default = 50_000)]
    pub daily_credits: i64,
}

impl Gallery {
    /// The Cloudflare networks: the configured ones, else the published list.
    #[must_use]
    pub fn cloudflare_networks(&self) -> Vec<ipnet::IpNet> {
        let list =
            if self.cloudflare_ip_ranges.trim().is_empty() { CLOUDFLARE_IP_RANGES } else { &self.cloudflare_ip_ranges };
        list.split(',').filter_map(|n| n.trim().parse().ok()).collect()
    }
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
        let connection = connection.acquire_timeout(laravel::time::SignedDuration::from_secs(seconds));
        database.connections.insert(default, connection);
    }
    database
}
