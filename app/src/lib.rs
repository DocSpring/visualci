//! VisualCI's server on Laravel Rust. Who owns which module, and the seams between them, are in sc-8900.

pub mod auth;
pub mod config;
pub mod forge;
pub mod http;
pub mod listeners;
pub mod models;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod storage;
pub mod testing;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_auth(|auth, _| {
            auth.session::<models::Users>();
        })
        .booted(async |app| {
            let config = app.config();
            http::security::check(config, config.app.env.is_production())?;
            Ok(())
        })
        .with_middleware(|middleware, _| {
            middleware.prepend(http::hosts::route_by_host);
            // Outermost, so every response gets the security headers, the host check's 404s included
            middleware.prepend(http::security::security_headers);
        })
        .with_routing(|routing, _| {
            routing.web(auth::routes).api(http::api::routes).health("/up");
        })
}
