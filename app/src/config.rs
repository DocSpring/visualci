//! VisualCI's configuration: every setting the server reads, in one typed struct ([`Config`]), read from
//! `VISUALCI_`-prefixed environment variables. The variables that Laravel Rust and the OAuth server read themselves keep
//! their own names and are described here too ([`schema`]), so the reference docs list everything one server needs.
//!
//! Each setting's doc comment, type, default, and whether it's required, required in production or secret are its
//! entry in the docs: `frontend/content/docs/self-hosting/environment-variables.md` and `app/.env.example` are
//! generated from them, and a test fails when either differs (`VISUALCI_GOLDEN_UPDATE=1` writes them).
//!
//! At boot ([`check`]) a missing or invalid setting, or one production needs, stops the app with every problem listed.
//! Then ([`report`]) the app logs what it runs with, secrets masked, and warns about each `VISUALCI_` variable nothing
//! reads, naming the closest one it knows.

use envschema::{Group, Settings, Variable};

/// The prefix of every VisualCI setting.
pub const PREFIX: &str = "VISUALCI_";

/// Every VisualCI setting. Each group is also a config section of its own (`Section<Storage>`, `Section<Stripe>`).
#[derive(Clone, Settings)]
pub struct Config {
    #[settings(nested)]
    pub storage: Storage,
    #[settings(nested)]
    pub renderer: Renderer,
    #[settings(nested)]
    pub hosts: HostUrls,
    #[settings(nested)]
    pub network: Network,
    #[settings(nested)]
    pub sign_ups: SignUps,
    #[settings(nested)]
    pub dev_login: DevLogin,
    #[settings(nested)]
    pub github_app: GithubApp,
    #[settings(nested)]
    pub gitlab: Gitlab,
    #[settings(nested)]
    pub postmark: Postmark,
    #[settings(nested)]
    pub team: Team,
    #[settings(nested)]
    pub stripe: Stripe,
    #[settings(nested)]
    pub cloudflare: Cloudflare,
    #[settings(nested)]
    pub gallery: Gallery,
    #[settings(nested)]
    pub live: Live,
    #[settings(nested)]
    pub limits: Limits,
    #[settings(nested)]
    pub heartbeats: Heartbeats,
    #[settings(nested)]
    pub processing: Processing,
}

/// S3-compatible storage for uploads, rendered pages and diff images: R2 in production, RustFS or MinIO in
/// development and CI. The app doesn't start without its endpoint, bucket and keys, so production never falls back
/// to a development store.
#[derive(Clone, Settings)]
#[settings(title = "Blob storage")]
pub struct Storage {
    /// The store's S3 endpoint.
    #[env("VISUALCI_S3_ENDPOINT", required, example = "https://<account>.r2.cloudflarestorage.com")]
    pub endpoint: String,
    /// The endpoint browsers and the CLI upload to and download from, when it differs from the one the server uses
    /// (a store the server reaches on a cluster-internal address). Images in the web app's Content-Security-Policy
    /// come from here too.
    #[env("VISUALCI_S3_PUBLIC_ENDPOINT")]
    pub public_endpoint: Option<String>,
    /// The bucket.
    #[env("VISUALCI_S3_BUCKET", required)]
    pub bucket: String,
    /// The bucket's region. R2 takes `auto`.
    #[env("VISUALCI_S3_REGION", default = "auto")]
    pub region: String,
    /// The access key's ID.
    #[env("VISUALCI_S3_ACCESS_KEY_ID", required, secret)]
    pub access_key_id: String,
    /// The access key's secret.
    #[env("VISUALCI_S3_SECRET_ACCESS_KEY", required, secret)]
    pub secret_access_key: String,
}

/// The renderers' API (`/internal/renderer`): the renderers claim PDFs to draw with a shared token, and a metrics
/// scraper reads their numbers with a token of its own.
#[derive(Clone, Settings)]
#[settings(title = "Renderers")]
pub struct Renderer {
    /// The token every renderer sends: the same value as the renderers' own `VISUALCI_RENDERER_TOKEN`.
    #[env("VISUALCI_RENDERER_TOKEN", required, secret)]
    pub token: String,
    /// The renderer version documents are drawn with: part of every render's cache key, and what a renderer's claim
    /// must match exactly. The image sets it from `docker/renderer.version`; don't set it yourself.
    #[env("VISUALCI_RENDERER_VERSION", required)]
    pub version: String,
    /// The token for `/internal/renderer/metrics` (Prometheus). Never give it to the renderers. Empty turns the
    /// endpoint off: no token matches it.
    #[env("VISUALCI_METRICS_TOKEN", default = "", secret)]
    pub metrics_token: String,
}

/// Routing by hostname: one server answers for the app, the API and the MCP server, and each host serves only its own
/// paths. Set all four, each its own host, or none: a self-hosted server on one host serves everything there.
#[derive(Clone, Settings)]
#[settings(title = "Hosts")]
pub struct HostUrls {
    /// The marketing site's address. Signed-out visitors to the app's front page go there.
    #[env("VISUALCI_SITE_URL", example = "https://visualci.com")]
    pub site: Option<String>,
    /// The web app's address, also used for the links in emails (`http://localhost` when unset).
    #[env("VISUALCI_APP_URL", example = "https://app.visualci.com")]
    pub app: Option<String>,
    /// The API's address, where the CLI and CI send builds. The CLI's own `VISUALCI_API_URL` names the same address.
    #[env("VISUALCI_API_URL", example = "https://api.visualci.com")]
    pub api: Option<String>,
    /// The MCP server's address, where coding agents connect, and the OAuth issuer (`OAUTH_ISSUER` must match it).
    #[env("VISUALCI_MCP_URL", example = "https://mcp.visualci.com")]
    pub mcp: Option<String>,
}

/// Behind a load balancer: which proxies' `X-Forwarded-For` to believe, and how the database pool behaves.
#[derive(Clone, Settings)]
#[settings(title = "Network and database")]
pub struct Network {
    /// The proxies in front of the app whose `X-Forwarded-For` is believed, as addresses or CIDR ranges. Behind them,
    /// a request's address is the nearest one that isn't a trusted proxy. Never include addresses untrusted code can
    /// send from, such as the renderers'.
    #[env("VISUALCI_TRUSTED_PROXIES", default = "10.0.0.0/8")]
    pub trusted_proxies: Vec<String>,
    /// More host names the MCP endpoint answers for, besides the configured hosts, the app's address and localhost
    /// (DNS rebinding protection). For a development server reached by another name.
    #[env("VISUALCI_MCP_HOSTS", default = "")]
    pub mcp_hosts: Vec<String>,
    /// How long, in seconds, a request waits for a pooled database connection before it fails with a 503 and
    /// Retry-After, rather than hanging while the queue grows (`schedule:run` waits 30).
    #[env("VISUALCI_DB_ACQUIRE_TIMEOUT", default = 5)]
    pub db_acquire_timeout: u64,
    /// The `application_name` of this process's database connections, in Postgres's metrics and
    /// `pg_stat_activity`, such as `visualci-web` or `visualci-worker`. Letters, digits, dashes and underscores, at
    /// most 63 characters; anything else is ignored.
    #[env("VISUALCI_DB_APPLICATION_NAME")]
    pub db_application_name: Option<String>,
}

/// Whether new people can sign up.
#[derive(Clone, Settings)]
#[settings(title = "Sign-ups")]
pub struct SignUps {
    /// `true` keeps sign-ups closed: someone new goes on the waitlist instead of getting an account. Production
    /// must set it either way, so a dropped setting never opens sign-ups by surprise; elsewhere they're open unless
    /// it's set.
    #[env("VISUALCI_WAITLIST", required_in_production)]
    pub waitlist: Option<bool>,
}

/// Development and tests only.
#[derive(Clone, Settings)]
#[settings(title = "Development sign-in")]
pub struct DevLogin {
    /// Lets anyone sign in as anyone by email, for local work and CI's screenshots. Only where `APP_ENV` is `local` or
    /// `testing`: anywhere else the app refuses to start with it on.
    #[env("VISUALCI_DEV_LOGIN", default = false)]
    pub enabled: bool,
}

/// The VisualCI GitHub App: checks and comments on pull requests, its webhook, and access that follows GitHub.
/// Sign-in with GitHub is its OAuth client, `GITHUB_CLIENT_ID` and `GITHUB_CLIENT_SECRET` (Laravel Rust, below).
#[derive(Clone, Settings)]
#[settings(title = "GitHub App")]
pub struct GithubApp {
    /// The App's ID.
    #[env("VISUALCI_GITHUB_APP_ID", required_in_production)]
    pub app_id: Option<String>,
    /// The App's private key: its PEM file, base64-encoded to fit on one line.
    #[env("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", secret, required_in_production)]
    pub private_key_base64: Option<String>,
    /// The App's webhook secret. Without it, the webhook (`/webhooks/github`) answers 404.
    #[env("VISUALCI_GITHUB_WEBHOOK_SECRET", secret, required_in_production)]
    pub webhook_secret: Option<String>,
}

/// GitLab, on gitlab.com or a GitLab of your own. Sign-in is its OAuth application, `GITLAB_CLIENT_ID` and
/// `GITLAB_CLIENT_SECRET` (Laravel Rust, below). GitLab has no app installations: a project gives VisualCI access by
/// adding its bot as a member.
#[derive(Clone, Settings)]
#[settings(title = "GitLab")]
pub struct Gitlab {
    /// The GitLab VisualCI's OAuth application and bot are on.
    #[env("VISUALCI_GITLAB_URL", default = "https://gitlab.com")]
    pub url: String,
    /// The bot's personal access token, with the `api` scope: access checks, commit statuses and merge request notes.
    #[env("VISUALCI_GITLAB_BOT_TOKEN", secret)]
    pub bot_token: Option<String>,
    /// The bot's username, for telling people whom to invite.
    #[env("VISUALCI_GITLAB_BOT_USERNAME", default = "visualci")]
    pub bot_username: String,
    /// Lets requests to an organization's server reach private addresses. Development only, for a local GitLab.
    #[env("VISUALCI_FORGE_PRIVATE_ADDRESSES", default = false)]
    pub private_addresses: bool,
}

/// Email through Postmark's API. Without a token nothing is sent, and the outbox keeps the emails pending.
#[derive(Clone, Settings)]
#[settings(title = "Email")]
pub struct Postmark {
    /// The Postmark server's API token.
    #[env("VISUALCI_POSTMARK_SERVER_TOKEN", secret, required_in_production)]
    pub token: Option<String>,
    /// Who emails come from.
    #[env("VISUALCI_MAIL_FROM", default = "VisualCI <support@visualci.com>")]
    pub from: String,
    /// Where replies go.
    #[env("VISUALCI_MAIL_REPLY_TO", default = "support@visualci.com")]
    pub reply_to: String,
}

/// The people running this VisualCI.
#[derive(Clone, Settings)]
#[settings(title = "Team")]
pub struct Team {
    /// Where new sign-ups and feedback are sent.
    #[env("VISUALCI_TEAM_EMAIL", default = "support@visualci.com")]
    pub email: String,
    /// Where each step of a new organization's onboarding is posted as JSON (`summary`, `subject`, `event`, `key`):
    /// sign-up, the GitHub App installed or removed, first project, token, build and review, failures, and someone
    /// who looks stuck. Unset: nothing is posted.
    #[env("VISUALCI_ONBOARDING_WEBHOOK_URL", secret)]
    pub onboarding_webhook_url: Option<String>,
}

/// Payments through Stripe. Production refuses to start on a test key, which would take no real payments while
/// granting real plans and credits.
#[derive(Clone, Settings)]
#[settings(title = "Payments")]
pub struct Stripe {
    /// Stripe's secret or restricted key: a live one (`sk_live_`, `rk_live_`) in production.
    #[env("VISUALCI_STRIPE_SECRET_KEY", secret, required_in_production)]
    pub secret_key: Option<String>,
    /// The webhook's signing secret. Stripe's endpoint is `/webhooks/stripe` on the API host.
    #[env("VISUALCI_STRIPE_WEBHOOK_SECRET", secret, required_in_production)]
    pub webhook_secret: Option<String>,
}

/// Cloudflare, for purging public gallery URLs from its cache after a change. Unset, nothing is purged.
#[derive(Clone, Settings)]
#[settings(title = "Cloudflare")]
pub struct Cloudflare {
    /// The zone the gallery's URLs are served from.
    #[env("VISUALCI_CLOUDFLARE_ZONE_ID", default = "")]
    pub zone_id: String,
    /// An API token that may purge that zone's cache.
    #[env("VISUALCI_CLOUDFLARE_PURGE_TOKEN", default = "", secret)]
    pub purge_token: String,
}

/// Public galleries.
#[derive(Clone, Settings)]
#[settings(title = "Gallery")]
pub struct Gallery {
    /// The most gallery credits one project is charged in a day: images past it are served free.
    #[env("VISUALCI_GALLERY_DAILY_CREDITS", default = 50_000)]
    pub daily_credits: i64,
}

/// The server-sent event streams the build and project pages and the CLI's `--wait` follow. The limits are each web
/// process's own: a stream past one is refused with a 429, and the page or the CLI reads on its own instead. A stream
/// holds no database connection while it waits.
#[derive(Clone, Settings)]
#[settings(title = "Live updates")]
pub struct Live {
    /// The most streams one web process keeps open at once.
    #[env("VISUALCI_LIVE_MAX_STREAMS", default = 2000)]
    pub max_streams: usize,
    /// The most streams one person, project token or visitor's address keeps open in one web process.
    #[env("VISUALCI_LIVE_MAX_STREAMS_PER_PRINCIPAL", default = 30)]
    pub max_streams_per_principal: usize,
    /// The most streams following one build in one web process.
    #[env("VISUALCI_LIVE_MAX_STREAMS_PER_BUILD", default = 100)]
    pub max_streams_per_build: usize,
    /// How long one stream lasts, in seconds. It then ends, and the browser or the CLI connects again, so access is
    /// checked again.
    #[env("VISUALCI_LIVE_STREAM_SECONDS", default = 1800)]
    pub stream_seconds: u64,
}

/// Limits on the work anyone on the internet can start: the GitHub App is public, so anyone can install it and send
/// its webhook deliveries, and MCP clients register themselves with the OAuth server. Each count is shared by every
/// web process (the cache store). A count fills at once and empties evenly: 60 a minute allows a burst of 60, then one
/// a second.
#[derive(Clone, Settings)]
#[settings(title = "Abuse limits")]
pub struct Limits {
    /// GitHub App deliveries a minute acted on at once for one installation set up for an organization on a paid plan
    /// (or linked to a project of one). Past it a delivery is kept and acted on later at this rate (GitHub never
    /// redelivers on its own). A paid installation's deliveries count against nothing shared.
    #[env("VISUALCI_GITHUB_WEBHOOKS_PER_INSTALLATION", default = 600)]
    pub webhooks_per_installation: u32,
    /// The same for an installation set up for an organization on the free plan, which anyone can make. Its deliveries
    /// also count against `VISUALCI_GITHUB_WEBHOOKS_TOTAL`.
    #[env("VISUALCI_GITHUB_WEBHOOKS_PER_FREE_INSTALLATION", default = 120)]
    pub webhooks_per_free_installation: u32,
    /// GitHub App deliveries a minute for one installation nobody has set up. Past it a delivery is dropped (a 202, and
    /// a warning in the log): nothing of a customer's depends on it. Its `installation` deliveries (installed,
    /// suspended, removed), which setting it up needs, count only in `VISUALCI_GITHUB_WEBHOOKS_TOTAL`.
    #[env("VISUALCI_GITHUB_WEBHOOKS_PER_UNCLAIMED_INSTALLATION", default = 60)]
    pub webhooks_per_unclaimed_installation: u32,
    /// GitHub App deliveries a minute for all the installations nobody has set up, together, so many strangers'
    /// installations can't crowd out customers' deliveries. Dropped as above past it.
    #[env("VISUALCI_GITHUB_WEBHOOKS_UNCLAIMED_TOTAL", default = 600)]
    pub webhooks_unclaimed_total: u32,
    /// GitHub App deliveries a minute for unclaimed and free installations together (paid installations' don't count).
    /// A free installation's delivery past it is kept for later; an unclaimed one's dropped.
    #[env("VISUALCI_GITHUB_WEBHOOKS_TOTAL", default = 6000)]
    pub webhooks_total: u32,
    /// The most megabytes of deliveries kept for later for one paid installation. Past a cap, a delivery is answered 503
    /// (GitHub logs it as failed, and the redelivery check sends it again later) with an error in the log.
    #[env("VISUALCI_GITHUB_WEBHOOKS_DEFERRED_PER_INSTALLATION_MB", default = 50)]
    pub webhooks_deferred_per_installation_mb: u64,
    /// The most megabytes kept for later for one free installation.
    #[env("VISUALCI_GITHUB_WEBHOOKS_DEFERRED_PER_FREE_INSTALLATION_MB", default = 5)]
    pub webhooks_deferred_per_free_installation_mb: u64,
    /// The most megabytes kept for later for every free installation together, so free installations, which anyone can
    /// make, can't fill the store paid ones need.
    #[env("VISUALCI_GITHUB_WEBHOOKS_DEFERRED_FREE_TOTAL_MB", default = 50)]
    pub webhooks_deferred_free_total_mb: u64,
    /// The most megabytes kept for later for every installation together.
    #[env("VISUALCI_GITHUB_WEBHOOKS_DEFERRED_TOTAL_MB", default = 500)]
    pub webhooks_deferred_total_mb: u64,
    /// OAuth client registrations (`/oauth/register`) a day from one address (an IPv6 address's /64, since one host
    /// gets a whole /64) for one redirect URI host. Hosted platforms (such as claude.ai's connectors) register their
    /// users' clients from shared addresses with their own callback host, so each gets a count of its own.
    #[env("VISUALCI_OAUTH_REGISTRATIONS_PER_REDIRECT_HOST", default = 50)]
    pub oauth_registrations_per_redirect_host: u32,
    /// OAuth client registrations a day from one address (or IPv6 /64) across every redirect host that isn't a known
    /// platform's, and three times that from an IPv6 /48.
    #[env("VISUALCI_OAUTH_REGISTRATIONS_PER_ADDRESS", default = 60)]
    pub oauth_registrations_per_address: u32,
    /// How many different redirect hosts (other than known platforms') one address registers clients for in a day.
    #[env("VISUALCI_OAUTH_REDIRECT_HOSTS_PER_ADDRESS", default = 3)]
    pub oauth_redirect_hosts_per_address: u32,
    /// Known platforms' callback hosts (a host or any subdomain of it): their users' MCP clients register from the
    /// platform's shared addresses, so each gets `VISUALCI_OAUTH_REGISTRATIONS_PER_PLATFORM_HOST` a day per address,
    /// outside the per-address limit.
    #[env("VISUALCI_OAUTH_PLATFORM_REDIRECT_HOSTS", default = "claude.ai,claude.com,chatgpt.com")]
    pub oauth_platform_redirect_hosts: Vec<String>,
    /// OAuth client registrations a day for one known platform's callback host from one address in the platform's
    /// published egress ranges.
    #[env("VISUALCI_OAUTH_REGISTRATIONS_PER_PLATFORM_HOST", default = 2000)]
    pub oauth_registrations_per_platform_host: u32,
    /// Replaces known platforms' egress ranges: `host=cidr,cidr;host=cidr`. Unset, claude.ai and claude.com use
    /// Anthropic's published outbound ranges and chatgpt.com OpenAI's published list, read daily.
    #[env("VISUALCI_OAUTH_PLATFORM_ADDRESSES", default = "")]
    pub oauth_platform_addresses: String,
    /// OAuth client registrations a day for one known platform's callback host from every address outside its egress
    /// ranges together: a shared pool, so naming a platform's host from elsewhere can use up only this.
    #[env("VISUALCI_OAUTH_PLATFORM_UNVERIFIED_PER_DAY", default = 2000)]
    pub oauth_platform_unverified_per_day: u32,
    /// Of that pool, how many one address may use in a day.
    #[env("VISUALCI_OAUTH_PLATFORM_UNVERIFIED_PER_ADDRESS", default = 500)]
    pub oauth_platform_unverified_per_address: u32,
    /// The most registered OAuth clients that have never connected. A registration past it first deletes the oldest of
    /// them registered over a day ago with no sign-in under way (a warning in the log), and is refused with a 429 while
    /// none is that old; `oauth:prune` deletes the rest after a week.
    #[env("VISUALCI_OAUTH_UNUSED_CLIENTS", default = 100_000)]
    pub oauth_unused_clients: i64,
    /// Past this many clients that have never connected, the oldest are deleted whatever their age, so young
    /// registrations can't keep new ones out.
    #[env("VISUALCI_OAUTH_UNUSED_CLIENTS_CEILING", default = 150_000)]
    pub oauth_unused_clients_ceiling: i64,
}

/// Processing builds (the worker), and the comparisons the web app computes in requests (a local run's early
/// comparisons, the previous-build view).
#[derive(Clone, Settings)]
#[settings(title = "Build processing")]
pub struct Processing {
    /// How many new image files one build's processing downloads and fingerprints at once. Each is decoded on a
    /// thread of its own, off the threads that serve requests and keep locks alive.
    #[env("VISUALCI_FINGERPRINT_CONCURRENCY", default = 8)]
    pub fingerprint_concurrency: usize,
    /// How many comparisons one web process computes at once for early comparisons and the previous-build view,
    /// whatever builds they're for (MCP's `get_snapshot` has its own slots, so a pod's peak is this plus those): early
    /// comparisons (`POST /api/v1/builds/{pid}/compare`, a local run checking each test) and the web app's "Compared
    /// with: previous build" view. Each downloads and diffs files in the request. An early comparison that finds no
    /// free slot within 8 seconds is answered 429 with `Retry-After: 10`, and the CLI asks again; the view waits 10
    /// seconds, then the page asks again.
    #[env("VISUALCI_COMPARE_CONCURRENCY", default = 2)]
    pub compare_concurrency: usize,
    /// How long a worker's build run goes on after `SIGTERM` (a rollout) before it stops between snapshots and queues
    /// its build again (`domain::shutdown`); 0 stops at once. The worker pods' `terminationGracePeriodSeconds` must be
    /// longer, by one snapshot's comparison and the queueing.
    #[env("VISUALCI_FINISH_RUNS_WITHIN_SECONDS", default = 0)]
    pub finish_runs_within_seconds: u64,
}

/// Each scheduled job pushes its result to a [Gatus](https://gatus.io) external endpoint, so a run that failed, or no
/// run at all, alerts. Each pair is the endpoint's URL and its token; a job without a URL pushes nothing.
#[derive(Clone, Settings)]
#[settings(title = "Heartbeats")]
pub struct Heartbeats {
    /// Email delivery (the worker, every five minutes).
    #[env("VISUALCI_EMAILS_HEARTBEAT_URL")]
    pub emails_url: Option<String>,
    /// Email delivery's token.
    #[env("VISUALCI_EMAILS_HEARTBEAT_TOKEN", secret)]
    pub emails_token: Option<String>,
    /// Sign-up notices to the team.
    #[env("VISUALCI_SIGNUPS_HEARTBEAT_URL")]
    pub signups_url: Option<String>,
    /// Sign-up notices' token.
    #[env("VISUALCI_SIGNUPS_HEARTBEAT_TOKEN", secret)]
    pub signups_token: Option<String>,
    /// The live-update check (every minute): a notification reaches each process's listener.
    #[env("VISUALCI_LIVE_HEARTBEAT_URL")]
    pub live_url: Option<String>,
    /// The live-update check's token.
    #[env("VISUALCI_LIVE_HEARTBEAT_TOKEN", secret)]
    pub live_token: Option<String>,
    /// Pruning expired device sign-ins.
    #[env("VISUALCI_DEVICE_PRUNE_HEARTBEAT_URL")]
    pub device_prune_url: Option<String>,
    /// Device sign-in pruning's token.
    #[env("VISUALCI_DEVICE_PRUNE_HEARTBEAT_TOKEN", secret)]
    pub device_prune_token: Option<String>,
    /// Syncing access from GitHub (the hourly recheck).
    #[env("VISUALCI_FORGE_SYNC_HEARTBEAT_URL")]
    pub forge_sync_url: Option<String>,
    /// Forge access sync's token.
    #[env("VISUALCI_FORGE_SYNC_HEARTBEAT_TOKEN", secret)]
    pub forge_sync_token: Option<String>,
    /// Image retention (daily).
    #[env("VISUALCI_RETENTION_HEARTBEAT_URL")]
    pub retention_url: Option<String>,
    /// Image retention's token.
    #[env("VISUALCI_RETENTION_HEARTBEAT_TOKEN", secret)]
    pub retention_token: Option<String>,
    /// The demo organization's daily reset.
    #[env("VISUALCI_DEMO_HEARTBEAT_URL")]
    pub demo_url: Option<String>,
    /// The demo reset's token.
    #[env("VISUALCI_DEMO_HEARTBEAT_TOKEN", secret)]
    pub demo_token: Option<String>,
    /// The builds sweep (every minute).
    #[env("VISUALCI_BUILDS_EXPIRE_HEARTBEAT_URL")]
    pub builds_expire_url: Option<String>,
    /// The builds sweep's token.
    #[env("VISUALCI_BUILDS_EXPIRE_HEARTBEAT_TOKEN", secret)]
    pub builds_expire_token: Option<String>,
    /// The daily check of snapshot groups.
    #[env("VISUALCI_GROUPS_CHECK_HEARTBEAT_URL")]
    pub groups_check_url: Option<String>,
    /// The groups check's token.
    #[env("VISUALCI_GROUPS_CHECK_HEARTBEAT_TOKEN", secret)]
    pub groups_check_token: Option<String>,
    /// The daily reminder to organizations whose credit override ends within a week.
    #[env("VISUALCI_CREDIT_OVERRIDES_HEARTBEAT_URL")]
    pub credit_overrides_url: Option<String>,
    /// The credit override reminder's token.
    #[env("VISUALCI_CREDIT_OVERRIDES_HEARTBEAT_TOKEN", secret)]
    pub credit_overrides_token: Option<String>,
    /// The check for GitHub App deliveries that failed (every ten minutes), which asks GitHub to redeliver them.
    #[env("VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_URL")]
    pub webhook_redelivery_url: Option<String>,
    /// The redelivery check's token.
    #[env("VISUALCI_WEBHOOK_REDELIVERY_HEARTBEAT_TOKEN", secret)]
    pub webhook_redelivery_token: Option<String>,
    /// Reading known platforms' published egress ranges (hourly; healthy while the copy kept is under two days old).
    #[env("VISUALCI_PLATFORM_ADDRESSES_HEARTBEAT_URL")]
    pub platform_addresses_url: Option<String>,
    /// The platform ranges check's token.
    #[env("VISUALCI_PLATFORM_ADDRESSES_HEARTBEAT_TOKEN", secret)]
    pub platform_addresses_token: Option<String>,
    /// Onboarding events to the team's webhook (every minute; fails when one waited over 10 minutes to be posted).
    #[env("VISUALCI_ONBOARDING_HEARTBEAT_URL")]
    pub onboarding_url: Option<String>,
    /// The onboarding events' token.
    #[env("VISUALCI_ONBOARDING_HEARTBEAT_TOKEN", secret)]
    pub onboarding_token: Option<String>,
    /// Image previews (every minute; fails after three failed runs, or over an hour behind the images stored).
    #[env("VISUALCI_BLOB_PREVIEWS_HEARTBEAT_URL")]
    pub blob_previews_url: Option<String>,
    /// The image previews' token.
    #[env("VISUALCI_BLOB_PREVIEWS_HEARTBEAT_TOKEN", secret)]
    pub blob_previews_token: Option<String>,
    /// Projects' webhook deliveries (every minute; fails when a delivery has been due for half an hour without an
    /// attempt, never because a team's endpoint is down).
    #[env("VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_URL")]
    pub project_webhooks_url: Option<String>,
    /// The webhook deliveries' token.
    #[env("VISUALCI_PROJECT_WEBHOOKS_HEARTBEAT_TOKEN", secret)]
    pub project_webhooks_token: Option<String>,
}

/// The variables Laravel Rust reads itself. VisualCI keeps the framework's names for them.
const FRAMEWORK: &[Variable] = &[
    Variable::new("APP_ENV", "`production`, `local` or `testing`. The image sets `production`.").default("production"),
    Variable::new(
        "APP_KEY",
        "Laravel's encryption key for sessions and cookies: 32 random characters. A new key signs everyone out.",
    )
    .secret()
    .required_in_production(),
    Variable::new(
        "APP_URL",
        "The server's address, for URLs the framework builds. On one host, the only address you set.",
    )
    .example("https://visualci.example.com"),
    Variable::new("APP_BASE_PATH", "Where the app's files are (`public/`, `storage/`). The image sets `/app`."),
    Variable::new("SERVER_HOST", "The address the web server listens on. The image sets `0.0.0.0`."),
    Variable::new("SERVER_PORT", "The web server's port. The image sets `5150`.").kind("integer"),
    Variable::new("LOG_CHANNEL", "Where logs go. The image sets `stderr`."),
    Variable::new("DATABASE_URL", "The Postgres URL, with its credentials.")
        .secret()
        .example("postgres://visualci:secret@db:5432/visualci"),
    Variable::new("DB_CONNECTION", "`pgsql`.").default("pgsql"),
    Variable::new(
        "DB_MAX_CONNECTIONS",
        "The most database connections each process holds. Keep the sum across processes within Postgres's limit. Each \
         minute's `schedule:run` raises it to 6 when lower: its dispatches run one after another, beside the builds sweep and one \
         daily task. It also waits up to 30 seconds for a connection, not VISUALCI_DB_ACQUIRE_TIMEOUT's 5.",
    )
    .kind("integer")
    .default("10"),
    Variable::new("CACHE_STORE", "`database`: the cache in Postgres, shared by every process."),
    Variable::new("SESSION_DRIVER", "`database`: sign-in sessions in Postgres, shared by every process."),
    Variable::new("QUEUE_CONNECTION", "`database`: the job queue in Postgres, worked by `queue:work`."),
    Variable::new("GITHUB_CLIENT_ID", "The GitHub App's OAuth client ID, for signing in with GitHub.")
        .required_in_production(),
    Variable::new("GITHUB_CLIENT_SECRET", "The GitHub App's OAuth client secret.").secret().required_in_production(),
    Variable::new("GITLAB_CLIENT_ID", "The GitLab OAuth application's ID, for signing in with GitLab."),
    Variable::new("GITLAB_CLIENT_SECRET", "The GitLab OAuth application's secret.").secret(),
];

/// The OAuth server's variables (oauth-provider-laravel), for MCP clients' sign-in.
const OAUTH: &[Variable] = &[
    Variable::new(
        "OAUTH_ISSUER",
        "The OAuth issuer: `VISUALCI_MCP_URL`. With the four hosts set, production refuses to start when it differs.",
    )
    .example("https://mcp.visualci.com"),
    Variable::new(
        "OAUTH_AUTHORIZATION_ENDPOINT",
        "The consent page: `/oauth/authorize` on `VISUALCI_APP_URL`, checked like `OAUTH_ISSUER`.",
    )
    .example("https://app.visualci.com/oauth/authorize"),
];

/// Variables only development machines and the test suite read. Never set them in production.
const DEVELOPMENT: &[Variable] = &[
    Variable::new(
        "VISUALCI_NOW",
        "Stands in for the clock in credit allowances (RFC 3339), for screenshots of seeded data.",
    ),
    Variable::new(
        "VISUALCI_APP_TEST_DATABASE_URL",
        "The tests' Postgres (each test borrows a copy of it). Default: CI's, \
         `postgres://visualci:visualci@127.0.0.1:55433/visualci_app_test`.",
    ),
    Variable::new(
        "VISUALCI_APP_TEST_S3_ENDPOINT",
        "The tests' blob store (RustFS or MinIO). Default: CI's, `http://127.0.0.1:59000`.",
    ),
    Variable::new("VISUALCI_EMAIL_SNAPSHOTS", "A folder the email tests write each email's HTML to, for review."),
    Variable::new(
        "VISUALCI_GOLDEN_UPDATE",
        "`1` makes the tests write their golden files (this page among them) instead of comparing.",
    ),
];

/// `VISUALCI_` variables that other programs read: the CLI and its clients, the renderers, the frontend's build and
/// CI's scripts.
/// The server ignores them, so a shell with a CLI token set gets no warning.
pub const OTHER_PROGRAMS: &[&str] = &[
    "VISUALCI_TOKEN",
    "VISUALCI_PROJECT",
    "VISUALCI_BUILD_ID",
    "VISUALCI_MODE",
    "VISUALCI_BRANCH",
    "VISUALCI_COMMIT",
    "VISUALCI_PR",
    "VISUALCI_BASE_BRANCH",
    "VISUALCI_ENVIRONMENT",
    "VISUALCI_GROUPS",
    "VISUALCI_CONFIG",
    "VISUALCI_VERSION",
    "VISUALCI_INSTALL_DIR",
    "VISUALCI_FAIL_FAST",
    "VISUALCI_SHARD",
    "VISUALCI_DISABLED",
    "VISUALCI_CLI",
    "VISUALCI_HEARTBEAT_FILE",
    "VISUALCI_ONCE",
    "VISUALCI_ANALYTICS",
    "VISUALCI_REQUIRE_WASM",
    "VISUALCI_SKIP_WASM",
    "VISUALCI_APP_BIN",
];

/// Every variable the server reads or knows: VisualCI's settings, then the framework's, the OAuth server's and the
/// ones only development and tests use.
#[must_use]
pub fn schema() -> envschema::Schema {
    Config::schema()
        .with_group(Group::external(
            "Laravel Rust",
            "The framework reads these itself, under its own names.",
            FRAMEWORK,
        ))
        .with_group(Group::external(
            "OAuth for MCP clients",
            "The OAuth server MCP clients sign in through (oauth-provider-laravel) reads these.",
            OAUTH,
        ))
        .with_group(Group::external("Development and tests", "Never set these in production.", DEVELOPMENT))
        .ignoring(OTHER_PROGRAMS)
}

/// Read every setting from Laravel's environment and set it: the whole [`Config`], and each group as a section of its
/// own. Each missing or invalid setting, and each one production needs and doesn't have, is kept for [`check`].
pub fn install(config: &mut laravel::config::Config, env: &laravel::config::Env) {
    let production = config.app.env.is_production();
    let source = |name: &str| env.get::<String>(name);
    let (settings, mut problems) = Config::load_reporting(&source, production);
    if production {
        problems.extend(schema().missing_in_production(&source));
    }

    tune_database(&mut config.database, &settings.network);
    crate::console::scheduler_pool::raise(&mut config.database, std::env::args_os());
    config
        .set(Problems(problems))
        .set(settings.storage.clone())
        .set(settings.renderer.clone())
        .set(settings.hosts.clone())
        .set(settings.network.clone())
        .set(settings.sign_ups.clone())
        .set(settings.dev_login.clone())
        .set(settings.github_app.clone())
        .set(settings.gitlab.clone())
        .set(settings.postmark.clone())
        .set(settings.team.clone())
        .set(settings.stripe.clone())
        .set(settings.cloudflare.clone())
        .set(settings.gallery.clone())
        .set(settings.live.clone())
        .set(settings.limits.clone())
        .set(settings.heartbeats.clone())
        .set(settings.processing.clone())
        .set(settings);
}

/// What [`install`] found wrong.
struct Problems(Vec<envschema::Problem>);

/// At boot, first: the app doesn't start with a required setting missing, a value its type can't take, or (in
/// production) a setting production needs unset. The error lists them all.
///
/// # Errors
/// Those problems.
pub fn check(config: &laravel::config::Config) -> laravel::Result<()> {
    match config.get::<Problems>() {
        Some(Problems(problems)) if !problems.is_empty() => {
            Err(laravel::Error::msg(envschema::Problems(problems.clone()).to_string()))
        }
        _ => Ok(()),
    }
}

/// At boot: log the settings the app runs with, secrets masked, and warn about each `VISUALCI_` variable in the
/// process's environment that nothing reads.
pub fn report(config: &laravel::config::Config) {
    if let Some(settings) = config.get::<Config>() {
        tracing::info!(settings = %settings.summary(), "VisualCI configuration");
    }
    warn_unknown(std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()));
}

/// Warn about each `VISUALCI_` variable in `names` that nothing reads (a typo, or a renamed or removed setting),
/// naming the closest known one. Returns the warnings.
pub fn warn_unknown(names: impl IntoIterator<Item = String>) -> Vec<envschema::Unknown> {
    let names: Vec<String> = names.into_iter().collect();
    let unknown = schema().unknown(PREFIX, names.iter().map(String::as_str));
    for variable in &unknown {
        tracing::warn!(variable = %variable.name, closest = variable.closest.unwrap_or(""), "{variable}");
    }
    unknown
}

/// The reference page, `frontend/content/docs/self-hosting/environment-variables.md`.
#[must_use]
pub fn docs_page() -> String {
    format!(
        "---\ntitle: Environment variables\ndescription: Every environment variable VisualCI's server reads: its \
         settings, the framework's and the OAuth server's, with their types, defaults and which ones production \
         needs.\n---\n\n<!-- Generated from app/src/config.rs: edit the settings there, then run app/'s tests with \
         VISUALCI_GOLDEN_UPDATE=1. -->\n\nThe server reads its settings from environment variables. VisualCI's own all \
         start with `VISUALCI_`; the framework's and the OAuth server's keep their own names. Set them for every \
         process (`serve`, `queue:work`, `schedule:work` and `migrate`); [Self-hosting](/docs/self-hosting/) says \
         which ones a first server needs. `app/.env.example` in the repository lists the same variables as a file \
         to fill in.\n\nThe server refuses to start when a required variable is missing or any variable has a value \
         its type can't take, and lists every such problem at once. With `APP_ENV=production` the variables marked \
         *required in production* are required too. At startup it logs the settings it runs with, secrets masked, \
         and warns about each `VISUALCI_` variable it doesn't read, naming the closest one it knows: a typo, or a \
         setting that was renamed. The CLI's variables (`VISUALCI_TOKEN`, `VISUALCI_PROJECT` and the rest) are \
         ignored.\n\nA boolean takes `true` or `false` (or `1`/`0`, `yes`/`no`, `on`/`off`). An empty value, or \
         `null`, is the same as not setting the variable.\n\n{}",
        schema().markdown()
    )
}

/// `app/.env.example`.
#[must_use]
pub fn dotenv_example() -> String {
    format!(
        "# VisualCI's server: every environment variable it reads. Generated from app/src/config.rs (run app/'s tests \
         with\n# VISUALCI_GOLDEN_UPDATE=1); the reference is https://visualci.com/docs/self-hosting/environment-variables/\n\n{}",
        schema().dotenv_example()
    )
}

/// A safe `application_name`: letters, digits, dashes and underscores, at most 63 characters; anything else is ignored.
fn application_name(name: &str) -> Option<String> {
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
fn tune_database(database: &mut laravel::config::database::Database, network: &Network) {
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

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn the_database_url_turns_the_statement_cache_off() {
        assert_eq!(without_statement_cache("postgres://a@db/app"), "postgres://a@db/app?statement-cache-capacity=0");
        assert_eq!(
            without_statement_cache("postgres://a@db/app?sslmode=require"),
            "postgres://a@db/app?sslmode=require&statement-cache-capacity=0"
        );
        assert_eq!(
            without_statement_cache("postgres://a@db/app?statement-cache-capacity=50"),
            "postgres://a@db/app?statement-cache-capacity=50"
        );
        assert_eq!(without_statement_cache(""), "");
    }

    #[test]
    fn an_application_name_is_used_only_when_it_is_safe() {
        assert_eq!(application_name(" visualci-web ").as_deref(), Some("visualci-web"));
        assert_eq!(application_name("visualci_worker").as_deref(), Some("visualci_worker"));
        assert_eq!(application_name(""), None);
        assert_eq!(application_name("web'; DROP TABLE x; --"), None);
        assert_eq!(application_name(&"a".repeat(64)), None);
    }

    #[test]
    fn the_schema_has_no_mistakes() {
        assert_eq!(schema().mistakes(PREFIX), Vec::<String>::new());
    }

    /// The CLI and the renderers share the prefix: a server setting may share a name with one of theirs only when it
    /// means the same thing (`VISUALCI_API_URL` is the API's address to both; the renderer token and version are the
    /// renderers' own values).
    #[test]
    fn no_setting_takes_another_programs_name() {
        let schema = schema();
        for name in OTHER_PROGRAMS {
            assert!(schema.variables().all(|v| v.name != *name), "{name} is another program's");
        }
    }

    #[test]
    fn every_default_is_valid() {
        let (_, problems) = Config::load_reporting(&|_: &str| None, false);
        assert!(problems.iter().all(|p| !p.message.contains("default")), "{problems:?}");
    }

    /// A captured log, for asserting what was logged.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn captured(f: impl FnOnce()) -> String {
        let log = Captured::default();
        let writer = log.clone();
        let subscriber =
            tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).without_time().finish();
        tracing::subscriber::with_default(subscriber, f);
        String::from_utf8(log.0.lock().unwrap().clone()).unwrap()
    }

    #[test]
    fn an_unknown_variable_is_warned_about_with_the_closest_known_one() {
        let names = ["VISUALCI_S3_BUKET", "VISUALCI_TOKEN", "VISUALCI_S3_BUCKET", "PATH", "S3_BUCKET"];
        let log = captured(|| {
            let unknown = warn_unknown(names.map(String::from));
            assert_eq!(unknown.len(), 1, "{unknown:?}");
        });
        assert!(log.contains("WARN"), "{log}");
        assert!(
            log.contains("VISUALCI_S3_BUKET is set, but nothing reads it (did you mean VISUALCI_S3_BUCKET?)"),
            "{log}"
        );
        assert!(!log.contains("VISUALCI_TOKEN"), "the CLI's: {log}");
    }

    #[test]
    fn secrets_are_masked_when_the_configuration_is_logged() {
        let env = [
            ("VISUALCI_S3_ENDPOINT", "http://127.0.0.1:59000"),
            ("VISUALCI_S3_BUCKET", "visualci-test"),
            ("VISUALCI_S3_ACCESS_KEY_ID", "key-id-not-for-logs"),
            ("VISUALCI_S3_SECRET_ACCESS_KEY", "s3-secret-not-for-logs"),
            ("VISUALCI_RENDERER_TOKEN", "renderer-secret-not-for-logs"),
            ("VISUALCI_RENDERER_VERSION", "7"),
            ("VISUALCI_STRIPE_SECRET_KEY", "sk_live_secret-not-for-logs"),
            ("VISUALCI_EMAILS_HEARTBEAT_TOKEN", "heartbeat-secret-not-for-logs"),
        ];
        let settings = Config::load(&env, false).expect("valid");
        let summary = settings.summary().to_string();
        let debug = format!("{settings:?}");
        let log = captured(|| tracing::info!(settings = %settings.summary(), "VisualCI configuration"));
        for shown in [&summary, &debug, &log] {
            assert!(!shown.contains("not-for-logs"), "{shown}");
        }
        assert!(summary.contains("VISUALCI_S3_BUCKET=visualci-test"), "{summary}");
        assert!(summary.contains("VISUALCI_RENDERER_TOKEN=<redacted>"), "{summary}");
        assert!(summary.contains("VISUALCI_RENDERER_VERSION=7"), "{summary}");
    }

    /// The docs page and `.env.example` are generated from the schema: CI fails when they differ.
    #[test]
    fn the_generated_docs_match_the_schema() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let files = [
            (root.join("../frontend/content/docs/self-hosting/environment-variables.md"), docs_page()),
            (root.join(".env.example"), dotenv_example()),
        ];
        let update = std::env::var("VISUALCI_GOLDEN_UPDATE").is_ok_and(|v| v == "1");
        for (path, expected) in files {
            if update {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, &expected).unwrap();
                continue;
            }
            let committed = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                committed == expected,
                "{} differs from app/src/config.rs's settings: run app/'s tests with VISUALCI_GOLDEN_UPDATE=1 and \
                 commit it",
                path.display()
            );
        }
    }
}
