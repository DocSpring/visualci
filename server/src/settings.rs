//! The `settings:` block of `config/<env>.yaml`.

use loco_rs::prelude::*;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Settings {
    /// The public URL of the site, without a trailing slash.
    pub public_url: String,
    /// The site, app, API and MCP hosts, for routing by hostname (`hosts.rs`). Without them every path is served on
    /// every host, and the app's links use `public_url`.
    #[serde(default)]
    pub hosts: Option<HostSettings>,
    /// GitHub's OAuth callback, when it isn't `<app>/auth/github/callback`. It must be one of the GitHub App's
    /// callback URLs.
    #[serde(default)]
    pub github_callback_url: Option<String>,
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
    /// Lets `/auth/dev-login` sign anyone in. Development and tests only.
    #[serde(default)]
    pub dev_login: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct HostSettings {
    /// `https://visualci.com`: the landing page, docs, llms.txt, install.sh and CLI downloads.
    pub site_url: String,
    /// `https://app.visualci.com`: the web app and sign-in.
    pub app_url: String,
    /// `https://api.visualci.com`: the REST API.
    pub api_url: String,
    /// `https://mcp.visualci.com`: the MCP server.
    pub mcp_url: String,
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

impl Settings {
    /// # Errors
    /// When `settings:` doesn't match.
    pub fn from_context(ctx: &AppContext) -> Result<Self> {
        ctx.config.settings::<Self>()
    }

    /// The web app's base URL, for links to its pages (builds, billing) and sign-in.
    #[must_use]
    pub fn app_url(&self) -> &str {
        self.hosts.as_ref().map_or(self.public_url.as_str(), |h| h.app_url.as_str()).trim_end_matches('/')
    }

    /// GitHub's OAuth callback URL.
    #[must_use]
    pub fn github_callback_url(&self) -> String {
        self.github_callback_url.clone().unwrap_or_else(|| format!("{}/auth/github/callback", self.app_url()))
    }
}
