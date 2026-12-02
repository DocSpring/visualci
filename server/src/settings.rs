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
    pub storage: StorageSettings,
    /// Shared secret the renderers authenticate with.
    pub renderer_token: String,
    /// The metrics scraper's own secret for `/internal/renderer/metrics`: the renderers never hold it, and the
    /// renderer token doesn't open metrics. Empty: metrics refuse everyone.
    #[serde(default)]
    pub metrics_token: String,
    /// 32 random bytes, base64 (`VISUALCI_SECRETS_KEY`): derives each project's GitLab webhook secret. Lives in
    /// 1Password and nowhere else, so a rebuilt cluster derives the same secrets.
    #[serde(default)]
    pub secrets_key: Option<String>,
    /// The renderer image's version, part of every render cache key: a new renderer means new renders.
    #[serde(default = "default_renderer_version")]
    pub renderer_version: String,
    #[serde(default)]
    pub github: Option<GithubSettings>,
    /// GitLab sign-in through VisualCI's OAuth application on gitlab.com (or one instance's).
    #[serde(default)]
    pub gitlab: Option<GitlabSettings>,
    #[serde(default)]
    pub stripe: Option<StripeSettings>,
    /// Transactional email through Postmark. Without it nothing is sent.
    #[serde(default)]
    pub email: Option<EmailSettings>,
    /// Lets `/auth/dev-login` sign anyone in. Development and tests only.
    #[serde(default)]
    pub dev_login: bool,
    /// Sign-ups are closed: someone signing in without an account goes on the waitlist (`models::waitlist`) instead
    /// of getting one. `VISUALCI_WAITLIST=1` turns it on too (tests).
    #[serde(default)]
    pub waitlist: bool,
}

impl Settings {
    /// Whether sign-ups are closed: the setting, or `VISUALCI_WAITLIST=1`, read each time so a test can turn it on.
    #[must_use]
    pub fn waitlist(&self) -> bool {
        self.waitlist || std::env::var("VISUALCI_WAITLIST").is_ok_and(|v| v == "1")
    }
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
pub struct GitlabSettings {
    /// `https://gitlab.com`, or a self-managed instance's URL.
    #[serde(default = "default_gitlab_url")]
    pub base_url: String,
    /// The OAuth application's ID and secret (scopes `read_user read_api`).
    pub client_id: String,
    pub client_secret: String,
    /// The VisualCI bot user's personal access token (`api` scope). Customers invite the bot to a project as a
    /// Developer (statuses, merge request notes, permission checks), or a Maintainer (VisualCI also adds the webhook).
    #[serde(default)]
    pub bot_token: Option<String>,
    /// The bot's username, for telling people whom to invite (default `visualci`).
    #[serde(default)]
    pub bot_username: Option<String>,
    /// '' for VisualCI's own GitLab (gitlab.com); a self-managed instance's base URL when the forge is built from one.
    #[serde(skip)]
    pub site: String,
}

fn default_gitlab_url() -> String {
    "https://gitlab.com".to_string()
}

#[derive(Clone, Debug, Deserialize)]
pub struct EmailSettings {
    pub postmark_server_token: String,
    /// `VisualCI <notifications@visualci.com>`
    pub from: String,
    /// Where replies go: `support@visualci.com`.
    pub reply_to: String,
    /// Where the team's notifications (new feedback) go: `support@visualci.com`, which lands in DocSpring's Intercom.
    pub team: String,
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

    /// The API's base URL (webhooks are on it).
    #[must_use]
    pub fn api_url(&self) -> &str {
        self.hosts.as_ref().map_or(self.public_url.as_str(), |h| h.api_url.as_str()).trim_end_matches('/')
    }

    /// The MCP server's base URL: the OAuth issuer, and `<mcp_url>/mcp` is the resource its tokens are for.
    #[must_use]
    pub fn mcp_url(&self) -> &str {
        self.hosts.as_ref().map_or(self.public_url.as_str(), |h| h.mcp_url.as_str()).trim_end_matches('/')
    }
}
