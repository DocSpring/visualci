//! Spike: VisualCI's MCP server and storage on Laravel Rust (see SPIKE.md).

pub mod http;
pub mod jobs;
pub mod models;

use laravel::auth::Authenticate;
use laravel::foundation::ApplicationBuilder;
use laravel::{Application, model};
use oauth_provider_laravel::{OAuthServiceProvider, OAuthTokens, RequireToken};

use crate::http::{builds, login, mcp};
use crate::models::User;

/// The users the session guard and the OAuth tokens both sign in.
pub type Users = model::Users<User>;

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_migrations(laravel::db::migrations!("database/migrations"))
        .with_providers(|providers| {
            providers.add(OAuthServiceProvider::<Users>::new());
        })
        .with_auth(|auth, _| {
            auth.session::<Users>();
        })
        .with_routing(|routing, _| {
            routing
                .web(|route| {
                    route.get("/", login::home);
                    route.get("/login", login::show);
                    route.post("/login", login::login);
                    route.post("/logout", login::logout);
                })
                .routes(|route| {
                    route.middleware(RequireToken::new()).middleware(Authenticate::via::<OAuthTokens<Users>>()).group(
                        |route| {
                            // rmcp's Streamable HTTP service, behind the OAuth token guard.
                            route.any("/mcp", mcp::handle);
                            route.post("/api/v1/snapshots/{id}/compare", builds::compare);
                            route.get("/api/v1/builds/{id}/events", builds::events);
                        },
                    );
                })
                .health("/up");
        })
}
