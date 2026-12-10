//! Reading a webhook delivery's body, for GitHub's [`super::webhooks::github`] and GitLab's
//! [`super::gitlab_webhook::receive`]: within a share of the process's budget and a deadline, so slow or oversized
//! bodies can't hold the web process.

/// GitHub sends deliveries of up to 25 MB.
pub const MAX_BODY: usize = 25 * 1024 * 1024;

/// The most delivery bytes one process holds before checking their signatures, in megabytes: a request takes a
/// megabyte of it for each megabyte of body as it arrives, not for what it declares, so a request that sends slowly
/// holds only what it has sent. Requests from outside GitHub's hook addresses that aren't refused
/// ([`super::webhook_senders`]) share a small budget of their own, so they can't use up GitHub's. A
/// request that waits more than [`BODY_WAIT_SECONDS`] for room gets a 503.
pub const IN_FLIGHT_BODY_MB: u32 = 100;
pub const OUTSIDE_GITHUB_BODY_MB: u32 = 8;
/// The most of the outside budget one sender's requests hold at once, in megabytes: an IPv4 address, or an IPv6 /64
/// (one host's usual allocation). Without it, anyone could send a few stalled requests with a well-formed signature
/// and hold the whole outside budget, so every other request from outside GitHub's addresses got a 503. A request
/// past its sender's share gets a 503 at once.
///
/// It's a mitigation, not a wall: four senders (four addresses, or four /64s of one wider IPv6 allocation) can still
/// share the 8 MB between them. And a real GitHub delivery classed as outside (the cache store failing to give GitHub's
/// addresses) that's over 2 MB, or a third at once from one GitHub address, gets a 503 too; the redelivery check
/// (`RedeliverFailedWebhooks`) sends a claimed installation's again.
pub const OUTSIDE_PER_SENDER_MB: u32 = 2;
const BODY_WAIT_SECONDS: u64 = 5;

/// Bodies must arrive at least this fast (bytes a second) once started, after a few seconds' grace: a request that
/// dribbles its body is cut off with a 408 instead of holding its share for the 30-second request limit.
pub const MIN_BODY_RATE: usize = 1024 * 1024;
const BODY_GRACE_SECONDS: u64 = 5;

/// The longest a body may take, whatever its declared size, well inside the 30-second request limit: a body that stops
/// arriving gets a 408 and a log line, not a 503 from the request limit with nothing logged. Without it a delivery that
/// declared no length (or 25 MB) had 5 + 25 seconds, the whole limit (7 Dec 2026, Sentry VISUALCI-PROD-SERVER-7: two
/// deliveries timed out while Cloudflare had an incident). GitHub gives up on a delivery after 10 seconds anyway, and
/// the redelivery check sends it again.
pub const MAX_BODY_SECONDS: u64 = 20;

fn body_budget(outside: bool) -> &'static tokio::sync::Semaphore {
    static GITHUB: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    static OUTSIDE: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    if outside {
        OUTSIDE.get_or_init(|| tokio::sync::Semaphore::new(OUTSIDE_GITHUB_BODY_MB as usize))
    } else {
        GITHUB.get_or_init(|| tokio::sync::Semaphore::new(IN_FLIGHT_BODY_MB as usize))
    }
}

/// Who sent a request, for its share of the outside budget: its IPv4 address, or its IPv6 address's /64.
fn sender(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip.to_canonical() {
        std::net::IpAddr::V6(v6) => std::net::IpAddr::V6((u128::from(v6) & (u128::MAX << 64)).into()),
        v4 => v4,
    }
}

/// Megabytes of the outside budget each sender's requests hold now.
fn shares() -> &'static std::sync::Mutex<std::collections::HashMap<std::net::IpAddr, u32>> {
    static SHARES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<std::net::IpAddr, u32>>> =
        std::sync::OnceLock::new();
    SHARES.get_or_init(Default::default)
}

/// One request's part of its sender's share, given back when dropped.
pub(super) struct Share {
    sender: std::net::IpAddr,
    mb: u32,
}

impl Share {
    /// Take one more megabyte of the sender's share, unless the sender holds [`OUTSIDE_PER_SENDER_MB`] already.
    fn grow(&mut self) -> bool {
        let mut shares = shares().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let held = shares.entry(self.sender).or_default();
        if *held >= OUTSIDE_PER_SENDER_MB {
            return false;
        }
        *held += 1;
        self.mb += 1;
        true
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        if self.mb == 0 {
            return;
        }
        let mut shares = shares().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(held) = shares.get_mut(&self.sender) {
            *held = held.saturating_sub(self.mb);
            if *held == 0 {
                shares.remove(&self.sender);
            }
        }
    }
}

/// What a request holds of the budget while its body is checked: given back when dropped.
pub(super) struct Held {
    _permits: Vec<tokio::sync::SemaphorePermit<'static>>,
    _share: Option<Share>,
}

/// Why a body couldn't be read.
pub(super) enum BodyError {
    TooLarge,
    TooSlow,
    Busy,
}

/// Read a delivery's body, taking a megabyte of the budget for each megabyte as it arrives, within a deadline from its
/// declared size at [`MIN_BODY_RATE`], at most [`MAX_BODY_SECONDS`]. `outside` is the sender's address when it isn't
/// one of GitHub's: such a request takes the outside budget, within its sender's share. The budget is given back when
/// the returned [`Held`] is dropped.
pub(super) async fn read_body(
    body: axum::body::Body,
    declared: Option<usize>,
    outside: Option<std::net::IpAddr>,
) -> Result<(Vec<u8>, Held), BodyError> {
    let share = outside.map(|ip| Share { sender: sender(ip), mb: 0 });
    read_body_in(body, declared, body_budget(outside.is_some()), share, MAX_BODY).await
}

/// [`read_body`] against a budget of the caller's, within `share` when there is one, and at most `max` bytes, checked
/// as the body arrives: GitLab's deliveries have their own budget (`gitlab_webhook::BODY_BUDGET_MB`), limit and
/// per-project places, and no sender's share.
pub(super) async fn read_body_in(
    body: axum::body::Body,
    declared: Option<usize>,
    budget: &'static tokio::sync::Semaphore,
    mut share: Option<Share>,
    max: usize,
) -> Result<(Vec<u8>, Held), BodyError> {
    use laravel::stream::StreamExt;
    use std::time::Duration;
    use tokio::time::Instant;
    const MB_BYTES: usize = 1024 * 1024;
    let size = declared.unwrap_or(max);
    let seconds = (BODY_GRACE_SECONDS + (size / MIN_BODY_RATE) as u64).min(MAX_BODY_SECONDS);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut buf: Vec<u8> = Vec::with_capacity(size.min(MB_BYTES));
    let mut held: Vec<tokio::sync::SemaphorePermit<'static>> = Vec::new();
    let mut stream = body.into_data_stream();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let chunk = match tokio::time::timeout(left, stream.next()).await {
            Err(_) => return Err(BodyError::TooSlow),
            Ok(None) => break,
            Ok(Some(Err(_))) => return Err(BodyError::TooLarge),
            Ok(Some(Ok(chunk))) => chunk,
        };
        if buf.len() + chunk.len() > max {
            return Err(BodyError::TooLarge);
        }
        buf.extend_from_slice(&chunk);
        while held.len() < buf.len().div_ceil(MB_BYTES) {
            if share.as_mut().is_some_and(|share| !share.grow()) {
                return Err(BodyError::Busy);
            }
            let wait = Duration::from_secs(BODY_WAIT_SECONDS).min(deadline.saturating_duration_since(Instant::now()));
            match tokio::time::timeout(wait, budget.acquire()).await {
                Ok(Ok(permit)) => held.push(permit),
                _ => return Err(BodyError::Busy),
            }
        }
    }
    Ok((buf, Held { _permits: held, _share: share }))
}

/// [`read_body`] for tests: the body's length, or why it couldn't be read (`too large`, `too slow`, `busy`).
///
/// # Errors
/// That.
pub async fn read_delivery_body(
    body: axum::body::Body,
    declared: Option<usize>,
    outside: Option<std::net::IpAddr>,
) -> Result<usize, &'static str> {
    match read_body(body, declared, outside).await {
        Ok((body, _)) => Ok(body.len()),
        Err(BodyError::TooLarge) => Err("too large"),
        Err(BodyError::TooSlow) => Err("too slow"),
        Err(BodyError::Busy) => Err("busy"),
    }
}
