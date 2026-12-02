//! VisualCI's server on Laravel Rust. Who owns which module, and the seams between them, are in sc-8900.

pub mod auth;
pub mod http;
pub mod models;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod testing;

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_auth(|auth, _| {
            auth.session::<laravel::model::Users<models::User>>();
        })
        .with_routing(|routing, _| {
            routing.api(http::api::routes).health("/up");
        })
}
