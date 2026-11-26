//! The `settings:` block of `config/<env>.yaml`.

use loco_rs::prelude::*;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Settings {
    /// The public URL of the app, without a trailing slash (links in GitHub checks and PR comments).
    pub public_url: String,
    pub storage: StorageSettings,
    /// Shared secret the renderers authenticate with.
    pub renderer_token: String,
    /// The renderer image's version, part of every render cache key: a new renderer means new renders.
    #[serde(default = "default_renderer_version")]
    pub renderer_version: String,
    #[serde(default)]
    pub github: Option<GithubSettings>,
    #[serde(default)]
    pub anthropic: Option<AnthropicSettings>,
    #[serde(default)]
    pub stripe: Option<StripeSettings>,
    /// Credits a new organization starts with.
    #[serde(default = "default_signup_credits")]
    pub signup_credits: i64,
    /// Lets `/auth/dev-login` sign anyone in. Development and tests only.
    #[serde(default)]
    pub dev_login: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct StorageSettings {
    /// S3 endpoint, such as `https://<account>.r2.cloudflarestorage.com` or `http://127.0.0.1:59000`.
    pub endpoint: String,
    /// The endpoint clients upload to, when it differs from the one the server uses (a cluster-internal MinIO).
    #[serde(default)]
    pub public_endpoint: Option<String>,
    pub bucket: String,
    #[serde(default = "default_region")]
    pub region: String,
    pub access_key_id: String,
    pub secret_access_key: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GithubSettings {
    pub app_id: String,
    /// The app's private key (PEM), base64-encoded so it fits on one line of config.
    pub private_key_base64: String,
    pub client_id: String,
    pub client_secret: String,
    #[serde(default)]
    pub webhook_secret: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct AnthropicSettings {
    pub api_key: String,
    pub model: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct StripeSettings {
    pub secret_key: String,
    pub webhook_secret: String,
}

fn default_renderer_version() -> String {
    "dev".to_string()
}

fn default_region() -> String {
    "auto".to_string()
}

const fn default_signup_credits() -> i64 {
    10_000
}

impl Settings {
    /// # Errors
    /// When `settings:` doesn't match.
    pub fn from_context(ctx: &AppContext) -> Result<Self> {
        ctx.config.settings::<Self>()
    }
}
