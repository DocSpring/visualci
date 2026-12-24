//! Counting the GitHub API calls each request and each job makes (sc-9124).
//!
//! A request handler must never make an unbounded number of GitHub calls: on 4 Dec 2026 `/github/setup` made projects
//! one after another, at about 4 s of GitHub calls each, until it hit the 30 s request limit and answered 503. Every
//! request runs inside [`count_github_calls`], and the application's HTTP client ([`client`]) counts each request it
//! sends to GitHub's API against the request (or job) it's sent for:
//!
//! - a request may make [`DEFAULT_BUDGET`] calls, or what [`BUDGETS`] allows it, with why. Past that the log gets an
//!   error naming the route, and under `APP_ENV=testing` the response becomes a 500 saying so, so any test that
//!   reaches a handler looping over a GitHub list fails CI;
//! - every request that made a call logs how many (`github_calls`), so one that starts paging through a long list
//!   shows up before it times out;
//! - a queued job counts its own calls ([`in_job`]), logged when it ends; a job's loops over pages stop at a page cap
//!   with an error saying which list was too long (`github_app`, `github`).
//!
//! The framework's social login exchanges a sign-in's code and reads `/user` with a client of its own, so those two
//! calls aren't counted. Tests run queued jobs inline, inside the request that dispatched them: [`in_job`] keeps a
//! job's calls off that request's count, as production does.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use laravel::config::app::Environment;
use laravel::http::client::Client;
use laravel::http::{Next, Request, Response, middleware};

tokio::task_local! {
    static CALLS: Arc<AtomicU32>;
}

/// The most GitHub calls a request may make unless [`BUDGETS`] names it.
pub const DEFAULT_BUDGET: u32 = 5;

/// A sign-in's callback: the person's verified addresses, only when no account has their GitHub account yet. With the
/// code exchange and `/user`, which the framework's client makes uncounted, that's three at most. What they can reach
/// is listed by a queued job after it (`sign_in_sync`; 4 Dec 2026: listing it in the callback took 6.3 s).
pub const SIGN_IN_BUDGET: u32 = 1;

/// The listing after a sign-in (`sign_in_sync`): one page of installations
/// ([`super::github::SIGN_IN_INSTALLATIONS`]) and at most [`super::github::SIGN_IN_REPOSITORY_PAGES`] pages of
/// repositories.
pub const SIGN_IN_SYNC_BUDGET: u32 = 1 + super::github::SIGN_IN_REPOSITORY_PAGES;

/// Linking a repository checks it live (`link::link_repository`): the installation that reaches it, the person's
/// permission (a token, their login, collaborator and permission), its ID (6), then its visibility and licence
/// (`open_source::refresh`: a token, the repository by its ID and its licence file (3), then when GitHub can't name
/// the licence at most 16 more: the tree and up to 6 texts an SPDX expression names, up to 6 a choice of licences
/// links to (a GNU notice's 7 are fewer), and the root's listing and up to two package manifests there
/// (`licence_manifest`). With a second token when it isn't cached, 26 at most. Checked at once so the project shows
/// whether it can be public and open source; a relink of the same repository queues the check instead
/// (`open_source_refresh`).
pub const LINK_BUDGET: u32 = 27;

/// Requests allowed more (or fewer) than [`DEFAULT_BUDGET`]: method, path (`*` is one segment), the most calls, and
/// why. Each is still a fixed number, whatever the size of the organization.
pub const BUDGETS: &[(&str, &str, u32, &str)] = &[
    (
        "GET",
        "/auth/github/callback",
        SIGN_IN_BUDGET,
        "a sign-in reads the person's verified addresses when no account has their GitHub account yet; the rest is a \
         queued job",
    ),
    ("PATCH", "/api/ui/orgs/*/projects/*", LINK_BUDGET, "updating a project may link its repository, checked live"),
    ("POST", "/mcp", LINK_BUDGET, "the update_project tool may link a repository, checked live"),
    ("POST", "/mcp/admin", LINK_BUDGET, "staff's recheck_project checks a repository's visibility and licence live"),
    (
        "POST",
        "/api/v1/builds/oidc",
        6 + LINK_BUDGET,
        "a GitHub Actions ID token's build checks the repository and its owner through the App (a token and the \
         repository), on a pull request its fork status and merge commit, and the new build posts its check (two). On \
         a repository's first run, its new project is linked as one admin, as the picker links it",
    ),
];

/// The most GitHub calls `method path` may make, and why when [`BUDGETS`] names it.
#[must_use]
pub fn budget(method: &str, path: &str) -> (u32, Option<&'static str>) {
    BUDGETS
        .iter()
        .find(|(m, pattern, _, _)| m.eq_ignore_ascii_case(method) && matches(pattern, path))
        .map_or((DEFAULT_BUDGET, None), |(_, _, n, why)| (*n, Some(*why)))
}

fn matches(pattern: &str, path: &str) -> bool {
    let path = path.trim_end_matches('/');
    let (mut p, mut s) = (pattern.split('/'), path.split('/'));
    loop {
        match (p.next(), s.next()) {
            (None, None) => return true,
            (Some("*"), Some(seg)) if !seg.is_empty() => {}
            (Some(a), Some(b)) if a == b => {}
            _ => return false,
        }
    }
}

/// Whether a URL is GitHub's API (api.github.com, or a GitHub Enterprise server's `/api/v3`).
fn is_github(url: &str) -> bool {
    let api = super::github_api();
    url.len() > api.len() && url[..api.len()].eq_ignore_ascii_case(&api) && url.as_bytes()[api.len()] == b'/'
}

/// Count one call against the current request or job, if there is one.
fn count(url: &str) {
    let _ = CALLS.try_with(|calls| {
        if is_github(url) {
            calls.fetch_add(1, Ordering::Relaxed);
        }
    });
}

/// GitHub calls counted so far for the current request or job (0 outside one).
#[must_use]
pub fn so_far() -> u32 {
    CALLS.try_with(|calls| calls.load(Ordering::Relaxed)).unwrap_or(0)
}

/// How long the client keeps an idle connection for reuse: less than the shortest keep-alive a server commonly uses
/// (5 s in Node and Apache; nginx's is 75 s). A server that closes an idle connection just as the client reuses it
/// fails the call with "connection closed before message completed", and the client can't tell whether a POST was
/// read, so it can't retry it (12 Dec 2026, build 5678: a setup page's installation token). Calls made together, as in
/// a request or a job, still share their connection.
pub const POOL_IDLE: std::time::Duration = std::time::Duration::from_secs(4);

/// The application's HTTP client: the framework's defaults, idle connections dropped after [`POOL_IDLE`], counting each
/// request to GitHub's API.
#[must_use]
pub fn client() -> Client {
    Client::new().configure_transport(|transport| transport.pool_idle_timeout(POOL_IDLE)).before_sending(|request| {
        if let Ok(url) = request.url() {
            count(url.as_str());
        }
        request
    })
}

/// Run a queued job's work with a count of its own, logged when it made any calls.
pub async fn in_job<F: Future>(job: &'static str, work: F) -> F::Output {
    let calls = Arc::new(AtomicU32::new(0));
    let out = CALLS.scope(calls.clone(), work).await;
    let n = calls.load(Ordering::Relaxed);
    if n > 0 {
        tracing::info!(job, github_calls = n, "GitHub calls");
    }
    out
}

/// Every request: count its GitHub calls and hold it to its budget ([`budget`]).
#[middleware]
pub async fn count_github_calls(request: Request, next: Next) -> Response {
    let (method, path) = (request.method().as_str().to_string(), request.path().to_string());
    let calls = Arc::new(AtomicU32::new(0));
    let response = CALLS.scope(calls.clone(), next.run(request)).await;
    let n = calls.load(Ordering::Relaxed);
    if n == 0 {
        return response;
    }
    let (allowed, _) = budget(&method, &path);
    if n <= allowed {
        tracing::info!(method, path, github_calls = n, "GitHub calls");
        return response;
    }
    tracing::error!(
        method,
        path,
        github_calls = n,
        budget = allowed,
        "a request made more GitHub calls than its budget: move the work to a queued job or cap it"
    );
    if matches!(laravel::config().app.env, Environment::Testing) {
        return Response::new(format!(
            "{method} {path} made {n} GitHub calls, over its budget of {allowed} (forge::calls): a request handler \
             must make a fixed number, whatever the organization's size. Move the work to a queued job, or name the \
             route in BUDGETS with why."
        ))
        .with_status(500);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_get_their_budgets() {
        assert_eq!(budget("GET", "/auth/github/callback").0, SIGN_IN_BUDGET);
        assert_eq!(budget("PATCH", "/api/ui/orgs/acme/projects/web").0, LINK_BUDGET);
        assert_eq!(budget("PATCH", "/api/ui/orgs/acme/projects/web/").0, LINK_BUDGET);
        assert_eq!(budget("GET", "/api/ui/orgs/acme/projects/web").0, DEFAULT_BUDGET);
        assert_eq!(budget("PATCH", "/api/ui/orgs/acme/projects/web/builds").0, DEFAULT_BUDGET);
        assert_eq!(budget("POST", "/github/setup").0, DEFAULT_BUDGET);
        assert_eq!(budget("POST", "/mcp").0, LINK_BUDGET);
        assert_eq!(budget("POST", "/mcp/admin").0, LINK_BUDGET, "recheck_project checks a repository live");
        assert_eq!(budget("POST", "/api/v1/builds/oidc").0, 6 + LINK_BUDGET, "a first run links its new project");
    }
}
