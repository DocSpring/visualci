//! The CLI's HTTP clients.

use std::time::Duration;

/// How long a connection may take to open. Without it, a connection to an address that never answers waits for the
/// operating system to give up, about 2 minutes on Linux (os error 110), before the API call is tried again: a
/// GitHub Actions run's `build create` hit that against Cloudflare's edge (7 Dec 2026). 10 s, then the call is tried
/// again (`Client::send_api`), resolving the host again.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// A client whose requests take at most `timeout` in all, and `CONNECT_TIMEOUT` to connect.
pub fn client(timeout: Duration) -> reqwest::Result<reqwest::blocking::Client> {
    with_connect_timeout(CONNECT_TIMEOUT, timeout)
}

fn with_connect_timeout(connect: Duration, timeout: Duration) -> reqwest::Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .connect_timeout(connect)
        .timeout(timeout)
        .user_agent(concat!("visualci-cli/", env!("CARGO_PKG_VERSION")))
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A connection to an address that never answers (TEST-NET-1, RFC 5737) gives up at the connect timeout, not the
    /// request's, with an error `Client::send_api` tries again (a connect error or a timeout). Where the network
    /// refuses it at once instead, it fails sooner still.
    #[test]
    fn a_connection_that_never_opens_gives_up_at_the_connect_timeout() {
        let http = with_connect_timeout(Duration::from_millis(300), Duration::from_secs(300)).unwrap();
        let started = std::time::Instant::now();
        let error = http.get("http://192.0.2.1:9/").send().unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(5), "took {:?}: {error}", started.elapsed());
        assert!(error.is_connect() || error.is_timeout(), "{error:?}");
    }
}
