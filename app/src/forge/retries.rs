//! Requests to GitHub's App API that ride out a passing failure: tried again on a timeout, a failed connection, a 429 or
//! a 5xx (7 Dec 2026, Sentry VISUALCI-PROD-SERVER-J).

use laravel::http::client;

/// A request to GitHub's App API that a passing hiccup shouldn't fail: each try waits at most 20 seconds, and a timeout,
/// a failed connection, a 429 or a 5xx is tried again, up to 3 tries in 60 seconds with a growing wait between them.
/// One timeout of `GET /app/hook/deliveries` failed a redelivery run (7 Dec 2026, Sentry VISUALCI-PROD-SERVER-J).
pub fn retried(request: client::PendingRequest) -> client::PendingRequest {
    use laravel::time::ToSpan;
    request
        .timeout(20.seconds())
        .retry(3, client::Backoff::exponential(1.seconds()))
        .retry_when(|error, _| passing(error))
        .total_timeout(60.seconds())
}

/// Whether a failed request is worth trying again: no answer (a timeout, a refused or dropped connection), or GitHub
/// busy (429) or failing (5xx). A 4xx other than 429 is the request's own fault, and fails at once.
#[must_use]
pub fn passing(error: &client::Error) -> bool {
    match error {
        client::Error::Connection(_) => true,
        client::Error::Status(response) => {
            let status = response.status().as_u16();
            status == 429 || status >= 500
        }
        _ => false,
    }
}

/// A failed request as its messages have always said it: `HTTP 404` for a status, else the error.
#[must_use]
pub fn status_or(error: &client::Error) -> String {
    match error.response() {
        Some(response) => format!("HTTP {}", response.status()),
        None => error.to_string(),
    }
}

/// Whether a forge failing like this is likely gone a moment later: no answer at all (the connection failed, dropped
/// or timed out), or a 5xx from GitHub or GitLab, whose messages end `HTTP 502` (VISUALCI-PROD-SERVER-Y: one 502 on
/// GitHub's `GET /repositories/{id}`; VISUALCI-PROD-SERVER-10: one on GitLab's `GET /user`). A 4xx isn't: a refused
/// or revoked token stays refused.
#[must_use]
pub fn transient(e: &laravel::Error) -> bool {
    if e.chain().any(|cause| matches!(cause.downcast_ref::<client::Error>(), Some(client::Error::Connection(_)))) {
        return true;
    }
    let e = e.to_string();
    (e.starts_with("GitHub: ") || e.starts_with("GitLab "))
        && e.split(": HTTP ").nth(1).is_some_and(|status| status.starts_with('5'))
}
