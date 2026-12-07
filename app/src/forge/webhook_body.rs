//! Reading a GitHub webhook delivery's body for [`super::webhooks::github`]: within a share of the process's budget
//! and a deadline, so slow or oversized bodies can't hold the web process.

/// GitHub sends deliveries of up to 25 MB.
pub const MAX_BODY: usize = 25 * 1024 * 1024;

/// The most delivery bytes one process holds before checking their signatures, in megabytes: a request takes a
/// megabyte of it for each megabyte of body as it arrives, not for what it declares, so a request that sends slowly
/// holds only what it has sent. Requests from outside GitHub's hook addresses
/// ([`from_github`](super::webhooks::from_github)) share a small budget of their own, so they can't use up GitHub's. A
/// request that waits more than [`BODY_WAIT_SECONDS`] for room gets a 503.
pub const IN_FLIGHT_BODY_MB: u32 = 100;
pub const OUTSIDE_GITHUB_BODY_MB: u32 = 8;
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

/// Why a body couldn't be read.
pub(super) enum BodyError {
    TooLarge,
    TooSlow,
    Busy,
}

/// Read a delivery's body, taking a megabyte of the budget for each megabyte as it arrives, within a deadline from its
/// declared size at [`MIN_BODY_RATE`], at most [`MAX_BODY_SECONDS`]. The budget is given back when the returned permits
/// are dropped.
pub(super) async fn read_body(
    body: axum::body::Body,
    declared: Option<usize>,
    outside: bool,
) -> Result<(Vec<u8>, Vec<tokio::sync::SemaphorePermit<'static>>), BodyError> {
    use laravel::stream::StreamExt;
    use std::time::Duration;
    use tokio::time::Instant;
    const MB_BYTES: usize = 1024 * 1024;
    let budget = body_budget(outside);
    let size = declared.unwrap_or(MAX_BODY);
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
        if buf.len() + chunk.len() > MAX_BODY {
            return Err(BodyError::TooLarge);
        }
        buf.extend_from_slice(&chunk);
        while held.len() < buf.len().div_ceil(MB_BYTES) {
            let wait = Duration::from_secs(BODY_WAIT_SECONDS).min(deadline.saturating_duration_since(Instant::now()));
            match tokio::time::timeout(wait, budget.acquire()).await {
                Ok(Ok(permit)) => held.push(permit),
                _ => return Err(BodyError::Busy),
            }
        }
    }
    Ok((buf, held))
}

/// [`read_body`] for tests: the body's length, or why it couldn't be read (`too large`, `too slow`, `busy`).
///
/// # Errors
/// That.
pub async fn read_delivery_body(
    body: axum::body::Body,
    declared: Option<usize>,
    outside: bool,
) -> Result<usize, &'static str> {
    match read_body(body, declared, outside).await {
        Ok((body, _)) => Ok(body.len()),
        Err(BodyError::TooLarge) => Err("too large"),
        Err(BodyError::TooSlow) => Err("too slow"),
        Err(BodyError::Busy) => Err("busy"),
    }
}
