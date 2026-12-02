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
