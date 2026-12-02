//! VisualCI's OAuth server for MCP clients (sc-8900, the auth side), on oauth-provider-laravel: the endpoints MCP
//! clients discover and call, the consent page (behind sign-in: `GET /login` sends a signed-out person to GitHub or
//! GitLab and back), and the `RequireToken` middleware and `OAuthTokens` guard the MCP routes use (`Tokens`).
//!
//! Configured as today's server is: the service is "VisualCI", and what it issues is prefixed `vca_` (access tokens),
//! `vcr_` (refresh) and `vcs_` (client secrets), distinct from personal (`vcu_`) and project (`vci_`) tokens, so secret
//! scanners can tell them apart. The issuer and resource come from the environment (`OAUTH_ISSUER`, the app's URL;
//! `OAUTH_RESOURCES`, `<mcp url>/mcp`).
//!
//! Only the `mcp` scope for now. Today's `admin` scope, for the staff-only `/mcp/admin` endpoint, must be granted to
//! staff alone, and the package's consent step grants what a client asks for: it comes with a consent hook that checks
//! `users.staff`.

use oauth_provider_laravel::{OAuthServiceProvider, OAuthTokens};

use crate::models::Users;

/// The guard MCP routes put behind `RequireToken`: `Authenticate::via::<Tokens>()`.
pub type Tokens = OAuthTokens<Users>;

/// The service provider `configure()` registers.
#[must_use]
pub fn provider() -> OAuthServiceProvider<Users> {
    OAuthServiceProvider::<Users>::new().configure(|config| {
        config.with_service_name("VisualCI").with_scopes(&["mcp"]).with_prefixes(oauth_provider::Prefixes {
            access: "vca_".into(),
            refresh: "vcr_".into(),
            client_secret: "vcs_".into(),
        })
    })
}
