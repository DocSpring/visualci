//! The app's own configuration sections, read from the environment.

use laravel::config::Section;

/// S3-compatible blob storage: R2 in production, RustFS or MinIO in development and CI.
#[derive(Clone, Debug, Section)]
pub struct Storage {
    /// Such as `https://<account>.r2.cloudflarestorage.com`, or `http://127.0.0.1:59000`.
    #[env("S3_ENDPOINT", default = "http://127.0.0.1:59000")]
    pub endpoint: String,
    /// The endpoint clients upload to, when it differs from the one the server uses (a cluster-internal store).
    #[env("S3_PUBLIC_ENDPOINT")]
    pub public_endpoint: Option<String>,
    #[env("S3_BUCKET", default = "visualci")]
    pub bucket: String,
    #[env("S3_REGION", default = "auto")]
    pub region: String,
    #[env("S3_ACCESS_KEY_ID", default = "visualci")]
    pub access_key_id: String,
    #[env("S3_SECRET_ACCESS_KEY", default = "visualci-dev-secret")]
    pub secret_access_key: String,
}
