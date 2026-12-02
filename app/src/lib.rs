//! VisualCI's server on Laravel Rust. Who owns which module, and the seams between them, are in sc-8900.

pub mod auth;
pub mod billing;
pub mod config;
pub mod domain;
pub mod forge;
pub mod heartbeat;
pub mod http;
pub mod listeners;
pub mod live;
pub mod models;
pub mod notify;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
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
            billing::check(config.section::<billing::Stripe>(), config.app.env.is_production())?;
            Ok(())
        })
        .with_middleware(|middleware, _| {
            // The load balancers in front (TRUSTED_PROXIES, comma-separated addresses or networks): the client's
            // address comes from their X-Forwarded-For, for the device sign-in's page and its per-address limit
            if let Ok(proxies) = std::env::var("TRUSTED_PROXIES")
                && let Err(e) =
                    middleware.try_trust_proxies(proxies.split(',').map(str::trim).filter(|p| !p.is_empty()))
            {
                tracing::warn!("TRUSTED_PROXIES: {e}; trusting no proxies");
            }
            middleware.prepend(http::hosts::route_by_host);
            // The site's signed-in hint is read by its script: plain, not encrypted
            middleware.replace(laravel::cookie::EncryptCookies::except([auth::sign_in::SIGNED_IN_HINT]));
            // Laravel's TrustHosts would trust APP_URL's host alone, refusing the API and MCP hosts and the pods' own
            // addresses (probes). `route_by_host` is the host check instead: each configured host reaches only its
            // own paths, and in production any other host only `/up` and the renderers' paths.
            middleware.trust_hosts(["*"]);
        })
        .with_routing(|routing, _| {
            routing
                .web(auth::routes)
                .api(http::api::routes)
                .routes(|route| {
                    route.post("/webhooks/stripe", billing::webhook::handle);
                    // GitHub sends deliveries of up to 25 MB
                    route
                        .post("/webhooks/github", forge::webhooks::github)
                        .middleware(laravel::http::middleware::LimitBody::megabytes(25));
                })
                .health("/up");
        })
}
