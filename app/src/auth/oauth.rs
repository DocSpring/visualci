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
//! Two scopes, each for one resource: `mcp` for `<mcp url>/mcp`, and `admin` for the staff-only `<mcp url>/mcp/admin`
//! ([`crate::mcp::admin`]). Each resource's metadata advertises only its own scope, so clients don't ask everyone for
//! `admin`. The package's consent step grants what a client asks for, so [`consent_scopes`] (in the `web` group,
//! after the session) decides first: the consent page asks for what's granted, and an approval asking for more is
//! refused. What's granted is as today's server's `granted_scopes` did: `admin` alone on the admin resource and
//! only for staff (anyone else gets a refusal page), and `mcp` alone everywhere else, whatever was asked for.
//!
//! The account page lists the apps connected to the person's account (`GET /api/ui/me/connections`) and disconnects
//! one (`DELETE /api/ui/me/connections?client_id=`), which revokes every token that app holds for them.

use laravel::auth::{Auth, Authenticated};
use laravel::container::Inject;
use laravel::http::{Next, Request, Response, middleware};
use laravel::prelude::*;
use laravel::rate_limit::Limit;
use oauth_provider_laravel::{OAuth, OAuthConfig, OAuthServiceProvider, OAuthTokens};
use serde_json::{Value, json};

use crate::config::HostUrls;
use crate::models::{User, Users};

/// The guard MCP routes put behind `RequireToken`: `Authenticate::via::<Tokens>()`.
pub type Tokens = OAuthTokens<Users>;

/// The scope `/mcp` needs.
pub const MCP_SCOPE: &str = "mcp";
/// The scope `/mcp/admin` needs: only staff can grant it ([`granted_scopes`]).
pub const ADMIN_SCOPE: &str = "admin";

/// The service provider `configure()` registers. Every MCP resource (`<url>/mcp`, from `OAUTH_RESOURCES` or the
/// default) gets its admin endpoint (`<url>/mcp/admin`) as a resource too, each advertising only its own scope.
#[must_use]
pub fn provider() -> OAuthServiceProvider<Users> {
    OAuthServiceProvider::<Users>::new().configure(|config| {
        let mut config = config.with_service_name("VisualCI").with_scopes(&[MCP_SCOPE, ADMIN_SCOPE]).with_prefixes(
            oauth_provider::Prefixes { access: "vca_".into(), refresh: "vcr_".into(), client_secret: "vcs_".into() },
        );
        let mcp: Vec<String> = config.resources.iter().filter(|r| r.ends_with("/mcp")).cloned().collect();
        for resource in mcp {
            let admin = format!("{resource}/admin");
            if !config.resources.contains(&admin) {
                config.resources.push(admin.clone());
            }
            config = config.with_resource_scopes(&resource, &[MCP_SCOPE]).with_resource_scopes(&admin, &[ADMIN_SCOPE]);
        }
        config
    })
}

/// Why someone who isn't staff can't connect to the admin endpoint.
pub const ADMIN_REFUSAL: &str = "Admin access to all organizations is only for VisualCI staff.";

/// The scopes to grant for a request to `resource`: `admin` alone on an admin resource (`.../mcp/admin`), and only for
/// staff (`Err` says why not); `mcp` everywhere else, whatever else was asked for.
///
/// # Errors
/// [`ADMIN_REFUSAL`], for someone who isn't staff asking for the admin resource.
pub fn granted_scopes(resource: &str, staff: bool) -> Result<Vec<String>, &'static str> {
    if is_admin_resource(resource) {
        if staff { Ok(vec![ADMIN_SCOPE.to_string()]) } else { Err(ADMIN_REFUSAL) }
    } else {
        Ok(vec![MCP_SCOPE.to_string()])
    }
}

/// Whether `resource` is an admin MCP endpoint (`.../mcp/admin`).
#[must_use]
pub fn is_admin_resource(resource: &str) -> bool {
    resource.trim_end_matches('/').ends_with("/mcp/admin")
}

/// The consent step's hook, in the `web` group after the session, on the authorization endpoint: `GET` shows the
/// consent page with the request's `scope` replaced by what [`granted_scopes`] grants the signed-in person, so the
/// page shows it and its form carries it; `POST` (the approval, which grants the posted `scope`) is refused unless it
/// posts exactly that. Someone who isn't staff asking for the admin endpoint gets a `403` page saying why. Anything
/// the package would refuse anyway (a bad request, a signed-out person) passes through untouched for it to answer.
///
/// The approval is checked rather than rewritten: the session middleware may have read its body already, and the
/// package reads that copy.
#[middleware]
pub async fn consent_scopes(auth: Auth<User>, oauth: Inject<OAuth>, request: Request, next: Next) -> Response {
    let endpoint = url::Url::parse(&oauth.config().authorization_endpoint)
        .map_or_else(|_| "/oauth/authorize".to_string(), |u| u.path().to_string());
    let get = request.method() == laravel::http::Method::GET;
    if request.path() != endpoint || !(get || request.method() == laravel::http::Method::POST) {
        return next.run(request).await;
    }
    let Ok(Some(user)) = auth.user().await else { return next.run(request).await };
    let (mut parts, body) = request.into_http().into_parts();
    let (raw, body) = if get {
        (parts.uri.query().unwrap_or_default().to_string(), body)
    } else {
        match axum::body::to_bytes(body, 64 * 1024).await {
            Ok(bytes) => (String::from_utf8_lossy(&bytes).into_owned(), axum::body::Body::from(bytes)),
            Err(_) => {
                return Response::new("The form is too large.")
                    .with_status(laravel::http::StatusCode::PAYLOAD_TOO_LARGE);
            }
        }
    };
    let refused = |why: &str| {
        Response::new(laravel::view("oauth::error", laravel::view::data! { message => why, status => 403 }))
            .with_status(laravel::http::StatusCode::FORBIDDEN)
            .with_header("cache-control", "private, no-store")
    };
    let granted = match oauth_provider::parse_params(&raw) {
        Ok(params) => match oauth.provider().authorization(&params).await {
            Ok(req) => match granted_scopes(&req.resource, user.staff) {
                Ok(granted) => Some((granted.join(" "), req.scopes.join(" "), req.redirect_uri.clone())),
                Err(why) => return refused(why),
            },
            Err(_) => None,
        },
        Err(_) => None,
    };
    let Some((granted, asked, redirect_uri)) = granted else {
        // An approval the OAuth server can't read as a valid request grants nothing: refused here too, whatever the
        // package would answer
        if !get {
            return refused("This connection request isn't valid any more. Start connecting the app again.");
        }
        return next.run(Request::from_http(axum::http::Request::from_parts(parts, body))).await;
    };
    let admin = granted == ADMIN_SCOPE;
    if get {
        let pairs: Vec<(String, String)> = url::form_urlencoded::parse(raw.as_bytes())
            .filter(|(k, _)| k != "scope")
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .chain([("scope".to_string(), granted)])
            .collect();
        let query = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(&pairs).finish();
        // Laravel's `Request::uri` reads the original URI when routing kept one: change both.
        if let Ok(uri) = format!("{}?{query}", parts.uri.path()).parse::<axum::http::Uri>() {
            parts.uri = uri;
        }
        if let Some(original) = parts.extensions.get_mut::<axum::extract::OriginalUri>()
            && let Ok(uri) = format!("{}?{query}", original.0.path()).parse()
        {
            original.0 = uri;
        }
    } else if asked != granted {
        return refused(&format!(
            "The app asked for \"{asked}\", and this account can grant \"{granted}\" here. Start connecting it again."
        ));
    }
    let response = next.run(Request::from_http(axum::http::Request::from_parts(parts, body))).await;
    if get && admin { admin_warning(response, &redirect_uri).await } else { response }
}

/// The addresses a registration counts against: an IPv4 address; or for IPv6, its /64 (one host gets a whole /64, so
/// counting each /128 would give it billions of counts) and its /48 (a site's allocation), each with a limit.
#[must_use]
pub fn registration_addresses(ip: std::net::IpAddr) -> Vec<String> {
    match ip {
        std::net::IpAddr::V4(v4) => vec![v4.to_string()],
        std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => vec![v4.to_string()],
            None => {
                let s = v6.segments();
                vec![
                    format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3]),
                    format!("{:x}:{:x}:{:x}::/48", s[0], s[1], s[2]),
                ]
            }
        },
    }
}

/// The host of a registration's first redirect URI (lowercased), or `-` when it has none a URL parser can read.
#[must_use]
pub fn redirect_host(body: &[u8]) -> String {
    redirect_hosts(body).into_iter().next().unwrap_or_else(|| "-".to_string())
}

/// The most different redirect hosts one registration may name.
pub const MAX_REDIRECT_HOSTS: usize = 5;

/// The distinct hosts (lowercased) of every redirect URI in a registration's body, in order; `["-"]` when none can be
/// read. A registration counts against each, and gets a platform's allowance only when every one is that platform's.
#[must_use]
pub fn redirect_hosts(body: &[u8]) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    if let Ok(v) = serde_json::from_slice::<Value>(body) {
        for uri in v["redirect_uris"].as_array().into_iter().flatten() {
            let host = uri
                .as_str()
                .and_then(|u| url::Url::parse(u).ok())
                .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
                .unwrap_or_else(|| "-".to_string());
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
    }
    if hosts.is_empty() {
        hosts.push("-".to_string());
    }
    hosts
}

/// The pool every unverified address shares for one platform's callback host.
#[must_use]
pub fn unverified_pool_key(platform: &str) -> String {
    format!("oauth:register:unverified:{platform}")
}

/// Registrations refused in the last hour (every limit), from five-minute counts in the cache store; `/status`
/// reports it.
pub async fn refused_last_hour() -> i64 {
    let now = laravel::now().timestamp().as_second() / 300;
    let keys: Vec<String> = (0..12).map(|n| format!("oauth:refused:{}", now - n)).collect();
    laravel::cache::many::<i64>(keys).await.map_or(0, |v| v.into_iter().flatten().sum())
}

/// How much of each platform's unverified pool has been used today (`/status`).
pub async fn platform_unverified_used(limits: &crate::config::Limits) -> serde_json::Map<String, Value> {
    let mut used = serde_json::Map::new();
    let pool = limits.oauth_platform_unverified_per_day.max(1);
    for p in &limits.oauth_platform_redirect_hosts {
        let p = p.trim().to_ascii_lowercase();
        if p.is_empty() {
            continue;
        }
        match laravel::rate_limit::check(&unverified_pool_key(&p), Limit::per_day(pool)).await {
            Ok(Ok(quota)) => {
                used.insert(p, json!(quota.limit().saturating_sub(quota.remaining())));
            }
            // Used up
            Ok(Err(over)) => {
                used.insert(p, json!(over.limit()));
            }
            Err(_) => {}
        }
    }
    used
}

/// A refused registration: counted (`/status` `oauth_registrations_refused_last_hour`), and a warning naming the limit
/// and host at most once a minute per process.
async fn refused(address: &str, limit: &'static str, hosts: &str) {
    use laravel::time::ToSpan;
    let bucket = laravel::now().timestamp().as_second() / 300;
    if let Err(e) = laravel::cache::increment_or_add(&format!("oauth:refused:{bucket}"), 1, 2.hours()).await {
        tracing::warn!(error = %e, "couldn't count a refused OAuth registration");
    }
    warn_refused(address, limit, hosts);
}

/// Whether `address` may register a client for these redirect hosts today: ones it has registered for already, or new
/// ones while it stays within `most` different hosts today (remembered in the cache store for a day from the first).
/// Concurrent registrations may slip one host past the limit.
async fn another_host_allowed(address: &str, wanted: &[String], most: u32) -> bool {
    use laravel::time::ToSpan;
    let key = format!("oauth:register-hosts:{address}");
    let mut hosts: Vec<String> = laravel::cache::get(&key).await.ok().flatten().unwrap_or_default();
    let new: Vec<&String> = wanted.iter().filter(|h| !hosts.contains(h)).collect();
    if new.is_empty() {
        return true;
    }
    if hosts.len() + new.len() > most as usize {
        return false;
    }
    hosts.extend(new.into_iter().cloned());
    if let Err(e) = laravel::cache::put(&key, hosts, 1.days()).await {
        tracing::warn!(error = %e, "couldn't remember an address's redirect hosts");
    }
    true
}

/// How many registrations a /48 may make in a day, as a multiple of a single address's overall limit.
const SITE_MULTIPLE: u32 = 3;

/// How old a never-connected client must be before a registration past the cap may delete it: a person may take a
/// while between registering a client and signing in (signing up, installing the GitHub App).
const UNUSED_CLIENT_MIN_AGE_SECONDS: i64 = 24 * 3600;

/// Anonymous client registrations (RFC 7591, `POST /oauth/register`, with or without a trailing slash): at most
/// `VISUALCI_OAUTH_REGISTRATIONS_PER_REDIRECT_HOST` a day from one address (or IPv6 /64) for one redirect URI host, `VISUALCI_OAUTH_REGISTRATIONS_PER_ADDRESS` across them (three times that from an IPv6 /48) and `VISUALCI_OAUTH_REDIRECT_HOSTS_PER_ADDRESS` different hosts; a registration whose every redirect host is a known platform's (`VISUALCI_OAUTH_PLATFORM_REDIRECT_HOSTS`, whose users register from its shared addresses) gets `VISUALCI_OAUTH_REGISTRATIONS_PER_PLATFORM_HOST` a day per address from the platform's egress ranges (`auth::platforms`), and from anywhere else a share of a pool for all such addresses (`VISUALCI_OAUTH_PLATFORM_UNVERIFIED_*`), outside those ([`registration_addresses`]), and at most
/// `VISUALCI_OAUTH_UNUSED_CLIENTS` clients that have never connected: a registration past that first deletes the oldest
/// of them (registered more than a day ago, with no sign-in under way), so a flood can't stop new MCP clients
/// registering, and the table stays bounded (sc-9144). Past the per-address limit, or when nothing old enough can make
/// room, a `429` with `Retry-After`.
#[middleware]
pub async fn limit_registrations(
    oauth: Inject<OAuth>,
    limits: laravel::config::Section<crate::config::Limits>,
    request: Request,
    next: Next,
) -> Response {
    if request.method() != laravel::http::Method::POST {
        return next.run(request).await;
    }
    let endpoint = oauth
        .config()
        .registration_endpoint
        .as_deref()
        .map(|e| url::Url::parse(e).map_or_else(|_| e.to_string(), |u| u.path().to_string()));
    let path = crate::http::hosts::normalized(request.path());
    if !endpoint.is_some_and(|e| path.trim_end_matches('/') == e.to_ascii_lowercase().trim_end_matches('/')) {
        return next.run(request).await;
    }
    let too_many = |wait: String| {
        Response::new(axum::Json(json!({
            "error": "too_many_requests",
            "error_description": "Too many client registrations: try again later, or reuse the client you registered.",
        })))
        .with_status(429)
        .with_header("retry-after", wait)
    };
    let addresses = registration_addresses(request.ip());
    let address = addresses.join(" ");
    // The redirect URI's host, from the registration's body (read once, then handed on)
    let (parts, body) = request.into_http().into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 64 * 1024).await else {
        return Response::new(axum::Json(
            json!({ "error": "invalid_client_metadata", "error_description": "too large" }),
        ))
        .with_status(413);
    };
    let hosts = redirect_hosts(&bytes);
    let request = Request::from_http(axum::http::Request::from_parts(parts, axum::body::Body::from(bytes)));
    if hosts.len() > MAX_REDIRECT_HOSTS {
        return Response::new(axum::Json(json!({
            "error": "invalid_redirect_uri",
            "error_description": format!("at most {MAX_REDIRECT_HOSTS} redirect hosts"),
        })))
        .with_status(400);
    }
    let first = &addresses[0];
    let per_address = limits.oauth_registrations_per_address.max(1);
    let platform = crate::auth::platforms::platform_of_all(&limits, &hosts);
    let label = hosts.join(",");
    let (counts, limit_name) = match platform {
        // Every redirect host is one platform's, from its published egress ranges: its own large count per address
        Some(p) if crate::auth::platforms::verified(&limits, &p, request.ip()).await => (
            vec![(
                format!("oauth:register:{first}:{p}"),
                Limit::per_day(limits.oauth_registrations_per_platform_host.max(1)),
            )],
            "platform (verified address)",
        ),
        // A platform's host from elsewhere: a share of one pool for every such address together
        Some(p) => (
            vec![
                (
                    format!("oauth:register:unverified:{first}:{p}"),
                    Limit::per_day(limits.oauth_platform_unverified_per_address.max(1)),
                ),
                (unverified_pool_key(&p), Limit::per_day(limits.oauth_platform_unverified_per_day.max(1))),
            ],
            "platform (unverified address)",
        ),
        None => {
            if !another_host_allowed(first, &hosts, limits.oauth_redirect_hosts_per_address.max(1)).await {
                refused(&address, "distinct redirect hosts per address", &label).await;
                return too_many("3600".into());
            }
            let mut counts: Vec<(String, Limit)> = hosts
                .iter()
                .map(|h| {
                    (
                        format!("oauth:register:{first}:{h}"),
                        Limit::per_day(limits.oauth_registrations_per_redirect_host.max(1)),
                    )
                })
                .collect();
            counts.push((format!("oauth:register:{first}"), Limit::per_day(per_address)));
            for site in addresses.iter().skip(1) {
                counts.push((
                    format!("oauth:register:{site}"),
                    Limit::per_day(per_address.saturating_mul(SITE_MULTIPLE)),
                ));
            }
            (counts, "per address and redirect host")
        }
    };
    let mut taken = Vec::new();
    for (key, limit) in counts {
        match laravel_cache::rate_limit::Bucket::new(&key, limit).attempt().await {
            Ok(Ok((_, bucket))) => taken.push(bucket),
            Ok(Err(over)) => {
                for bucket in &taken {
                    let _ = bucket.give_back().await;
                }
                let wait = over
                    .headers()
                    .get(axum::http::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("60")
                    .to_string();
                refused(&address, limit_name, &label).await;
                return too_many(wait);
            }
            Err(e) => {
                for bucket in &taken {
                    let _ = bucket.give_back().await;
                }
                tracing::error!(error = %e, "OAuth registration limit: the cache store didn't answer");
                return Response::new(axum::Json(json!({ "error": "temporarily_unavailable" })))
                    .with_status(503)
                    .with_header("retry-after", "30");
            }
        }
    }
    match make_room_for_a_client(limits.oauth_unused_clients.max(1), limits.oauth_unused_clients_ceiling.max(1)).await {
        Ok(true) => next.run(request).await,
        Ok(false) => {
            refused(&address, "clients that never connected", &label).await;
            too_many("600".into())
        }
        Err(e) => {
            tracing::error!(error = %e, "OAuth registration: couldn't count the clients that never connected");
            Response::new(axum::Json(json!({ "error": "temporarily_unavailable" })))
                .with_status(503)
                .with_header("retry-after", "30")
        }
    }
}

/// Warn that registrations are being refused, at most once a minute per process (a flood doesn't flood the log), with
/// how many were refused since the last warning.
fn warn_refused(address: &str, why: &'static str, hosts: &str) {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static LAST: OnceLock<Mutex<(Option<Instant>, u64)>> = OnceLock::new();
    let mut last = LAST.get_or_init(|| Mutex::new((None, 0))).lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    last.1 += 1;
    if last.0.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
        let refused = std::mem::take(&mut last.1);
        last.0 = Some(Instant::now());
        tracing::warn!(address, limit = why, hosts, refused, "OAuth client registrations refused (429)");
    }
}

/// Keep the clients that have never connected under `cap`: past `ceiling`, the oldest are deleted whatever their age
/// (a flood of young registrations can't fill the table); between the two, the oldest registered over a day ago, with
/// no authorization code (no sign-in under way), make room for one more. Returns whether there's room. Concurrent
/// registrations may overshoot by how many arrive at once, which the next one corrects.
async fn make_room_for_a_client(cap: i64, ceiling: i64) -> laravel::Result<bool> {
    let unused: Option<i64> =
        laravel::db::query!("SELECT COUNT(*) FROM oauth_clients WHERE last_connected_at IS NULL").scalar().await?;
    let mut unused = unused.unwrap_or(0);
    let over_ceiling = unused - ceiling.max(cap) + 1;
    if over_ceiling > 0 {
        let deleted = laravel::db::query!(
            "DELETE FROM oauth_clients WHERE client_key IN (SELECT c.client_key FROM oauth_clients c \
               WHERE c.last_connected_at IS NULL \
                 AND NOT EXISTS (SELECT 1 FROM oauth_codes k WHERE k.client_key = c.client_key) \
               ORDER BY c.created_at LIMIT {over_ceiling})"
        )
        .delete()
        .await?;
        tracing::warn!(
            deleted,
            ceiling,
            "OAuth clients that never connected deleted, whatever their age: past the ceiling"
        );
        unused -= i64::try_from(deleted).unwrap_or(0);
    }
    let excess = unused - cap + 1;
    if excess <= 0 {
        return Ok(true);
    }
    // `created_at` is in microseconds
    let before = (laravel::now().timestamp().as_second() - UNUSED_CLIENT_MIN_AGE_SECONDS) * 1_000_000;
    let deleted = laravel::db::query!(
        "DELETE FROM oauth_clients WHERE client_key IN (SELECT c.client_key FROM oauth_clients c \
           WHERE c.last_connected_at IS NULL AND c.created_at < {before} \
             AND NOT EXISTS (SELECT 1 FROM oauth_codes k WHERE k.client_key = c.client_key) \
           ORDER BY c.created_at LIMIT {excess})"
    )
    .delete()
    .await?;
    if deleted > 0 {
        tracing::warn!(deleted, cap, "OAuth clients that never connected deleted to make room: the cap is reached");
    }
    Ok(i64::try_from(deleted).unwrap_or(0) >= excess)
}

/// The admin consent page's warning, under its heading: what admin access lets the app do, and the host the person is
/// sent back to, so a staff member can see a client that isn't theirs before allowing it. It uses the consent page's
/// own `warning` and `muted` styles.
async fn admin_warning(response: Response, redirect_uri: &str) -> Response {
    let (mut parts, body) = response.into_http().into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 1024 * 1024).await else {
        return Response::new("The consent page couldn't be shown.")
            .with_status(laravel::http::StatusCode::INTERNAL_SERVER_ERROR);
    };
    let html = String::from_utf8_lossy(&bytes).into_owned();
    let page = match html.split_once("</h1>") {
        Some((head, rest)) if parts.status.is_success() => format!("{head}</h1>\n{}{rest}", admin_notice(redirect_uri)),
        _ => html,
    };
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    Response::from_http(axum::http::Response::from_parts(parts, axum::body::Body::from(page)))
}

/// The notice itself, escaped.
#[must_use]
pub fn admin_notice(redirect_uri: &str) -> String {
    let host = url::Url::parse(redirect_uri)
        .ok()
        .and_then(|u| u.host_str().map(|h| u.port().map_or_else(|| h.to_string(), |p| format!("{h}:{p}"))))
        .unwrap_or_else(|| redirect_uri.to_string());
    let escape = |s: &str| {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
    };
    format!(
        "    <p class=\"warning\" role=\"alert\"><strong>Admin access.</strong> This app could read every \
         organization's data, change plans, re-run builds and resolve customers' emails and feedback, as you. Every \
         call is recorded.</p>\n    <p>After you allow it, you're sent to <strong><code>{}</code></strong>. Allow it \
         only if you started this connection, from an app you run on that address.</p>\n",
        escape(&host)
    )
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

pub fn routes(route: &mut Router) {
    route.get("/api/ui/me/connections", connections);
    route.delete("/api/ui/me/connections", disconnect);
}

/// `GET /api/ui/me/connections`: the apps (MCP clients) connected to the signed-in person's account, newest first:
/// each one's `client_id`, name, whether it's a client VisualCI knows (`verified`), when it connected and when it last
/// used a token. Only the person's own.
pub async fn connections(
    Authenticated(user): Authenticated<User>,
    oauth: Inject<OAuth>,
) -> laravel::Result<Json<Value>> {
    let list = oauth.connections(&oauth_provider_laravel::subject(&user)).await?;
    let apps: Vec<Value> = list
        .into_iter()
        .map(|c| {
            json!({
                "client_id": c.client_id,
                "name": c.name,
                "verified": oauth.config().known(&c.client_id).is_some(),
                "connected_at": c.connected_at.to_rfc3339(),
                "last_used_at": c.last_used_at.map(|t| t.to_rfc3339()),
            })
        })
        .collect();
    Ok(Json(json!({ "connections": apps })))
}

#[laravel::query]
pub struct DisconnectQuery {
    client_id: String,
}

/// `DELETE /api/ui/me/connections?client_id=`: ends every connection of one app to the signed-in person's account.
/// Its access and refresh tokens stop working at once; `revoked` counts them. Another person's connections to the same
/// app are untouched.
pub async fn disconnect(
    Authenticated(user): Authenticated<User>,
    oauth: Inject<OAuth>,
    Query(q): Query<DisconnectQuery>,
) -> laravel::Result<Json<Value>> {
    let revoked = oauth.disconnect(&oauth_provider_laravel::subject(&user), &q.client_id).await?;
    Ok(Json(json!({ "revoked": revoked })))
}
