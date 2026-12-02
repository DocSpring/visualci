//! VisualCI's OAuth server for MCP clients (sc-8900, the auth side), on oauth-provider-laravel: the endpoints MCP
//! clients discover and call, the consent page (behind sign-in: `GET /login` sends a signed-out person to GitHub or
//! GitLab and back), and the `RequireToken` middleware and `OAuthTokens` guard the MCP routes use (`Tokens`).
//!
//! Configured as today's server is: the service is "VisualCI", and what it issues is prefixed `vca_` (access tokens),
//! `vcr_` (refresh) and `vcs_` (client secrets), distinct from personal (`vcu_`) and project (`vci_`) tokens, so secret
//! scanners can tell them apart. With routing by hostname, the issuer is the MCP host (`OAUTH_ISSUER` =
//! `VISUALCI_MCP_URL`), which serves the metadata, registration and token endpoints, and tokens are for
//! `<mcp url>/mcp`; the consent page is on the app host, where the session is (`OAUTH_AUTHORIZATION_ENDPOINT` =
//! `<VISUALCI_APP_URL>/oauth/authorize`). [`check`] stops a production boot when they don't say so. A token's
//! subject is the person's pid, never their row ID.
//!
//! Only the `mcp` scope for now. Today's `admin` scope, for the staff-only `/mcp/admin` endpoint, must be granted to
//! staff alone, and the package's consent step grants what a client asks for: it comes with a consent hook that checks
//! `users.staff`.

use oauth_provider_laravel::{OAuthServiceProvider, OAuthTokens};

use oauth_provider_laravel::OAuthConfig;

use crate::http::hosts::HostUrls;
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

/// At boot: with routing by hostname, the issuer must be the MCP host and the consent page the app host's
/// `/oauth/authorize`, or MCP clients can't connect (their metadata would send them to a host that doesn't serve
/// those paths). Production fails to boot when they differ; elsewhere a mismatch is only logged.
///
/// # Errors
/// In production, when the OAuth URLs don't match the hosts.
pub fn check(oauth: &OAuthConfig, hosts: &HostUrls, production: bool) -> laravel::Result<()> {
    let trim =
        |s: &Option<String>| s.as_deref().map(|u| u.trim().trim_end_matches('/').to_string()).filter(|u| !u.is_empty());
    let (Some(app), Some(mcp)) = (trim(&hosts.app), trim(&hosts.mcp)) else { return Ok(()) };
    let mut wrong = Vec::new();
    if trim(&oauth.issuer).as_deref() != Some(mcp.as_str()) {
        wrong.push(format!("OAUTH_ISSUER must be {mcp}"));
    }
    let consent = format!("{app}/oauth/authorize");
    if trim(&oauth.authorization_endpoint).as_deref() != Some(consent.as_str()) {
        wrong.push(format!("OAUTH_AUTHORIZATION_ENDPOINT must be {consent}"));
    }
    let resource = format!("{mcp}/mcp");
    let resources: Vec<String> = oauth.resources.iter().map(|r| r.trim().trim_end_matches('/').to_string()).collect();
    if !resources.is_empty() && !resources.contains(&resource) {
        wrong.push(format!("OAUTH_RESOURCES must include {resource}"));
    }
    if wrong.is_empty() {
        return Ok(());
    }
    let message = format!("MCP clients can't connect: {}", wrong.join("; "));
    if production {
        return Err(laravel::Error::msg(message));
    }
    tracing::warn!("{message}");
    Ok(())
}
