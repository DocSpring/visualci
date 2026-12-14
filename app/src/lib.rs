//! VisualCI's server on Laravel Rust. Who owns which module, and the seams between them, are in sc-8900.

pub mod auth;
pub mod billing;
pub mod config;
pub mod console;
pub mod domain;
pub mod events;
pub mod forge;
pub mod heartbeat;
pub mod held_slot;
pub mod http;
pub mod image_work;
pub mod jobs;
pub mod listeners;
pub mod live;
pub mod mcp;
pub mod models;
pub mod notify;
pub mod onboarding;
pub mod reporting;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod skills;
pub mod startup;
pub mod storage;
pub mod testing;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// The migrations' contents hash (build.rs): reading it makes them part of this crate's compile key, so a new
/// migration rebuilds it.
const _MIGRATIONS_HASH: &str = env!("VISUALCI_MIGRATIONS_HASH");

/// Sentry's settings: its DSN, environment and the rest from `SENTRY_*` (none set: Sentry stays off), and this build's
/// commit as the release. No request bodies, cookies or addresses are sent.
fn sentry_options() -> sentry::ClientOptions {
    let mut options = sentry::ClientOptions::new();
    options.release = (http::status::COMMIT != "dev").then(|| http::status::COMMIT.into());
    options.environment = std::env::var("APP_ENV").ok().map(Into::into);
    options.send_default_pii = false;
    options
}

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        // Every failure Laravel logs at error level goes to Sentry too, when SENTRY_DSN is set, naming the queued job
        // it came from (reporting.rs)
        .with_logging(|logging, _| {
            logging.layer(reporting::layer());
        })
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_providers(|providers| {
            providers.add(auth::oauth::provider());
        })
        .with_auth(|auth, _| {
            auth.session::<models::Users>();
        })
        // Every VisualCI setting, from the environment (config.rs). Expired sessions are swept daily
        // (auth::device::sweep_sessions), never on a request's way out: the session lottery is off (sc-11292).
        .with_config(|config, env| {
            config::install(config, env);
            config.session.lottery = laravel::lottery::Lottery::odds(0, 100);
        })
        .with_services(|app| {
            // Started in a boot hook, after Laravel loads .env; the container keeps the guard, which flushes on exit
            app.singleton(|_| async { Ok(sentry::init(sentry_options())) });
            // Counts each request's GitHub calls against its budget (forge::calls)
            app.instance(forge::calls::client());
            app.social().extend("gitlab", |config| forge::gitlab::Driver {
                url: config.section::<config::Gitlab>().url.clone(),
            });
            // Sign-in, and the one-time authorization that adds a repository's webhook (forge::forgejo_hooks)
            app.social().extend("forgejo", |config| forge::forgejo::Driver {
                url: config.section::<config::Forgejo>().url.clone(),
                scopes: forge::forgejo::SIGN_IN_SCOPES,
            });
            app.social().extend(forge::forgejo::HOOKS_PROVIDER, |config| forge::forgejo::Driver {
                url: config.section::<config::Forgejo>().url.clone(),
                scopes: forge::forgejo::HOOK_SCOPES,
            });
        })
        .booted(async |app| {
            app.resolve::<sentry::ClientInitGuard>().await.map(drop)?;
            let config = app.config();
            let production = config.app.env.is_production();
            config::check(config)?;
            config::report(config);
            auth::oauth::check(
                config.section::<oauth_provider_laravel::OAuthConfig>(),
                config.section::<config::HostUrls>(),
                production,
            )?;
            http::hosts::check(config.section::<config::HostUrls>(), production)?;
            forge::check_github(config)?;
            // The bot's GitLab, when it isn't gitlab.com: its project URLs parse as GitLab's (sc-11971)
            forge::register_gitlab_instance(&config.section::<config::Gitlab>().url);
            let self_hosted = config.section::<config::SelfHosting>().enabled;
            billing::check(config.section::<config::Stripe>(), production, self_hosted)?;
            let hosts = config.section::<config::HostUrls>();
            let urls = [&hosts.site, &hosts.app, &hosts.api, &hosts.mcp].into_iter().flatten().map(String::as_str);
            billing::check_self_hosted(self_hosted, &urls.chain([config.app.url.as_str()]).collect::<Vec<_>>())?;
            http::security::check(config, production)?;
            http::app_head::load(config);
            config.section::<config::DevLogin>().check(&config.app.env)?;
            http::server_timing::listen(&*app.resolve::<laravel::db::DatabaseManager>().await?);
            // A new pod's first connections can fail while its network or DNS comes up (Sentry E): wait, then start
            if startup::long_running(std::env::args_os()) {
                startup::wait_for_database().await?;
            }
            // Before a web pod listens: its assets for pages of the build before or after it (`http::assets`)
            if startup::serving(std::env::args_os()) {
                http::assets::publish().await;
                // The renderers' own port, which believes no forwarded address (`http::renderer_port`)
                http::renderer_port::listen(config.section::<config::Renderer>().port, config.server.port);
            }
            Ok(())
        })
        // `app_head()`: the app's stylesheet and theme for server-rendered pages (the OAuth consent page)
        .with_views(|views, _| {
            views.minijinja(http::app_head::register);
        })
        .with_middleware(|middleware, config| {
            let proxies = config.section::<config::Network>().trusted_proxies.clone();
            if let Err(e) = middleware.try_trust_proxies(proxies) {
                tracing::error!(error = %e, "VISUALCI_TRUSTED_PROXIES: trusting no proxies");
            }
            middleware.prepend(http::hosts::route_by_host);
            // The web app's API answers say where their time went (sc-11292); inside the GitHub count, to report it
            middleware.prepend(http::server_timing::server_timing);
            // Every request's GitHub calls, held to a fixed budget (sc-9124)
            middleware.prepend(forge::calls::count_github_calls);
            // Anonymous OAuth client registrations, limited per address and in total (sc-9144)
            middleware.prepend(auth::oauth::limit_registrations);
            // The site's signed-in hint is read by its script: plain, not encrypted
            middleware.replace(laravel::cookie::EncryptCookies::except([auth::sign_in::SIGNED_IN_HINT]));
            // Laravel's TrustHosts would trust APP_URL's host alone, refusing the API and MCP hosts and the pods' own
            // addresses (probes). `route_by_host` is the host check instead: each configured host reaches only its
            // own paths, and in production any other host only `/up` and the renderers' paths.
            middleware.trust_hosts(["*"]);
            // The development sign-in (refused in production and unless VISUALCI_DEV_LOGIN is on) is posted by CI's screenshot
            // scripts, which send no Sec-Fetch-Site and hold no CSRF token yet
            middleware.replace(laravel::http::middleware::PreventRequestForgery::new().except(["auth/dev-login"]));
            // Every request's body has a deadline from its declared length, before anything reads it
            middleware.prepend(http::body_deadline::body_deadline);
            // Outermost, so every response gets the security headers, the host check's 404s included
            middleware.prepend(http::security::security_headers);
        })
        .with_routing(|routing, config| {
            // The development sign-in exists only in local and testing, with VISUALCI_DEV_LOGIN on
            if config::DevLogin::routable(config) {
                routing.web(|route| {
                    route.post("/auth/dev-login", auth::sign_in::dev_login);
                });
            }
            routing
                .web(auth::routes)
                .web(http::ui::routes)
                .api(http::api::routes)
                .routes(|route| {
                    // cigen's pass-record store, at the API's /cigen
                    http::cigen_store::routes(route);
                    route.post("/webhooks/stripe", billing::webhook::handle);
                    route.post("/webhooks/postmark", notify::bounces::webhook);
                    // A GitLab project's own webhook (its secret is the project's)
                    route
                        .post("/webhooks/gitlab/{project}", forge::gitlab_webhook::receive)
                        .middleware(laravel::http::middleware::LimitBody::megabytes(2));
                    // A Forgejo repository's own webhook, signed with the project's secret
                    route
                        .post("/webhooks/forgejo/{project}", forge::forgejo_webhook::receive)
                        .middleware(laravel::http::middleware::LimitBody::megabytes(2));
                    route.get("/status", http::status::status);
                    // MCP clients: a person's OAuth token (the guard joins with the OAuth server, #57) or a personal
                    // or project token.
                    route.any("/mcp", mcp::handle);
                    // Staff's ops agents: an OAuth token with the `admin` scope, for a staff user (mcp::admin)
                    route.any("/mcp/admin", mcp::admin::handle);
                    // GitHub sends deliveries of up to 25 MB
                    route
                        .post("/webhooks/github", forge::webhooks::github)
                        .middleware(laravel::http::middleware::LimitBody::megabytes(25));
                })
                .routes(http::renderer::routes)
                .routes(http::gallery::routes)
                .routes(http::badges::routes)
                .health("/up");
        })
        .with_commands(|commands, _| {
            commands.add::<console::retention::RetentionPrune>();
            commands.add::<console::retention::GroupsCheck>();
            commands.add::<console::retention::BlobsCheck>();
            commands.add::<console::demo::DemoReset>();
            commands.add::<console::demo::ScreenshotsSeed>();
            commands.add::<console::staff::UserSetStaff>();
            commands.add::<console::staff::OrgAddMember>();
            commands.add::<console::staff::OrgSetPlan>();
            commands.add::<console::staff::GithubLinkInstallation>();
            commands.add::<console::staff::OrgDelete>();
            commands.add::<console::staff::ProjectGrantOpenSource>();
            commands.add::<console::staff::StripeSetup>();
            commands.add::<console::credits::OrgSetCredits>();
            commands.add::<console::credits::OverrideReminders>();
        })
}
