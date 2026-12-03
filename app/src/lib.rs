//! VisualCI's server on Laravel Rust. Who owns which module, and the seams between them, are in sc-8900.

pub mod auth;
pub mod billing;
pub mod config;
pub mod console;
pub mod domain;
pub mod events;
pub mod forge;
pub mod heartbeat;
pub mod http;
pub mod jobs;
pub mod listeners;
pub mod live;
pub mod mcp;
pub mod models;
pub mod notify;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod skills;
pub mod storage;
pub mod testing;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_providers(|providers| {
            providers.add(auth::oauth::provider());
        })
        .with_auth(|auth, _| {
            auth.session::<models::Users>();
        })
        .with_services(|app| {
            app.social().extend("gitlab", |config| forge::gitlab::Driver {
                url: config.section::<forge::gitlab::GitlabConfig>().url.clone(),
            });
        })
        .booted(async |app| {
            let config = app.config();
            auth::oauth::check(
                config.section::<oauth_provider_laravel::OAuthConfig>(),
                config.section::<http::hosts::HostUrls>(),
                config.app.env.is_production(),
            )?;
            http::hosts::check(config.section::<http::hosts::HostUrls>(), config.app.env.is_production())?;
            forge::check_github(config)?;
            config.section::<auth::sign_in::SignUps>().check(config.app.env.is_production())?;
            billing::check(config.section::<billing::Stripe>(), config.app.env.is_production())?;
            http::security::check(config, config.app.env.is_production())?;
            config.section::<auth::sign_in::DevLogin>().check(&config.app.env)?;
            notify::postmark::check(config.section::<notify::postmark::Postmark>(), config.app.env.is_production())?;
            forge::github_app::check(
                config.section::<forge::github_app::GithubApp>(),
                config.section::<auth::sign_in::ForgeApps>(),
                config.app.env.is_production(),
            )?;
            Ok(())
        })
        .with_middleware(|middleware, _| {
            if let Err(e) = middleware.try_trust_proxies(config::trusted_proxies()) {
                tracing::error!(error = %e, "TRUSTED_PROXIES: trusting no proxies");
            }
            middleware.prepend(http::hosts::route_by_host);
            // The site's signed-in hint is read by its script: plain, not encrypted
            middleware.replace(laravel::cookie::EncryptCookies::except([auth::sign_in::SIGNED_IN_HINT]));
            // Laravel's TrustHosts would trust APP_URL's host alone, refusing the API and MCP hosts and the pods' own
            // addresses (probes). `route_by_host` is the host check instead: each configured host reaches only its
            // own paths, and in production any other host only `/up` and the renderers' paths.
            middleware.trust_hosts(["*"]);
            // The development sign-in (refused in production and unless DEV_LOGIN is on) is posted by CI's screenshot
            // scripts, which send no Sec-Fetch-Site and hold no CSRF token yet
            middleware.replace(laravel::http::middleware::PreventRequestForgery::new().except(["auth/dev-login"]));
            // Outermost, so every response gets the security headers, the host check's 404s included
            middleware.prepend(http::security::security_headers);
        })
        .with_routing(|routing, config| {
            // The development sign-in exists only in local and testing, with DEV_LOGIN on
            if auth::sign_in::DevLogin::routable(config) {
                routing.web(|route| {
                    route.post("/auth/dev-login", auth::sign_in::dev_login);
                });
            }
            routing
                .web(auth::routes)
                .web(http::ui::routes)
                .api(http::api::routes)
                .routes(|route| {
                    route.post("/webhooks/stripe", billing::webhook::handle);
                    route.get("/status", http::status::status);
                    // MCP clients: a person's OAuth token (the guard joins with the OAuth server, #57) or a personal
                    // or project token.
                    route.any("/mcp", mcp::handle);
                    // GitHub sends deliveries of up to 25 MB
                    route
                        .post("/webhooks/github", forge::webhooks::github)
                        .middleware(laravel::http::middleware::LimitBody::megabytes(25));
                })
                .routes(http::renderer::routes)
                .routes(http::gallery::routes)
                .health("/up");
        })
        .with_commands(|commands, _| {
            commands.add::<console::retention::RetentionPrune>();
            commands.add::<console::retention::GroupsCheck>();
            commands.add::<console::demo::DemoReset>();
            commands.add::<console::demo::ScreenshotsSeed>();
        })
}
