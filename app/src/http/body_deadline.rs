//! A deadline on every request's body, so a body that stops arriving gets a 408 and a log line within seconds instead
//! of holding its request until the 30-second request limit answers 503 with nothing logged (Sentry
//! VISUALCI-PROD-SERVER-7, 9 Dec 2026: Cloudflare passed on a GitHub delivery's headers and never its body).
//!
//! It wraps the body before any handler or extractor reads it (laravel's `Request` extractor reads the whole body with
//! no deadline of its own). A body that declares its length has [`GRACE`] plus a second for each [`RATE`] bytes of it;
//! one that doesn't earns that time as its bytes arrive. Big snapshot images don't come this way: clients send them
//! straight to the blob store with the upload URLs the API gives out.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, Bytes};
use futures_util::Stream;
use laravel::http::{Next, Request, Response, middleware};
use tokio::time::{Instant, Sleep};

/// Time any body has, whatever its size.
pub const GRACE: Duration = Duration::from_secs(5);
/// The slowest a body may arrive after [`GRACE`]: 2 MB a second.
pub const RATE: usize = 2 * 1024 * 1024;

/// How long a body of `bytes` may take.
#[must_use]
pub fn allowance(bytes: usize) -> Duration {
    GRACE + Duration::from_secs_f64(bytes as f64 / RATE as f64)
}

/// A body's stream, cut off with an error when its deadline passes, which the middleware answers with a 408.
struct Deadlined<S> {
    inner: S,
    started: Instant,
    declared: Option<usize>,
    received: usize,
    sleep: Pin<Box<Sleep>>,
    late: Arc<AtomicBool>,
}

impl<S: Stream<Item = Result<Bytes, axum::Error>> + Unpin> Stream for Deadlined<S> {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match Pin::new(&mut self.inner).poll_next(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                self.received += chunk.len();
                if self.declared.is_none() {
                    let until = self.started + allowance(self.received);
                    self.sleep.as_mut().reset(until);
                }
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(Some(Err(e))) => Poll::Ready(Some(Err(std::io::Error::other(e)))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => match self.sleep.as_mut().poll(cx) {
                Poll::Ready(()) => {
                    self.late.store(true, Ordering::Relaxed);
                    let message = format!("the request's body stopped arriving after {} bytes", self.received);
                    Poll::Ready(Some(Err(std::io::Error::new(std::io::ErrorKind::TimedOut, message))))
                }
                Poll::Pending => Poll::Pending,
            },
        }
    }
}

/// Whether a request has a body to wait for, and its declared length: one that declares a length above 0, or a POST,
/// PUT or PATCH that declares none (sent in chunks, or over HTTP/2).
fn has_body(request: &Request) -> Option<Option<usize>> {
    let declared = request.header("content-length").and_then(|n| n.parse::<usize>().ok());
    let sends = matches!(request.method().as_str(), "POST" | "PUT" | "PATCH");
    match declared {
        Some(0) => None,
        Some(n) => Some(Some(n)),
        None if sends || request.header("transfer-encoding").is_some() => Some(None),
        None => None,
    }
}

/// The rest of the request runs boxed (`Box::pin`): in a debug build each async middleware nests the next one's future in
/// its own on the stack, and one more layer took a gallery test past its thread's stack.
#[middleware]
pub async fn body_deadline(request: Request, next: Next) -> Response {
    let Some(declared) = has_body(&request) else {
        return Box::pin(next.run(request)).await;
    };
    let late = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let raw = request.into_http().map(|body| {
        let deadline = started + allowance(declared.unwrap_or(0));
        Body::from_stream(Deadlined {
            inner: body.into_data_stream(),
            started,
            declared,
            received: 0,
            sleep: Box::pin(tokio::time::sleep_until(deadline)),
            late: Arc::clone(&late),
        })
    });
    let request = Request::from_http(raw);
    let path = request.path().to_string();
    let response = Box::pin(next.run(request)).await;
    if late.load(Ordering::Relaxed) {
        tracing::warn!(path, declared = ?declared, waited_ms = started.elapsed().as_millis(), "request body too slow");
        return Response::new("the request's body arrived too slowly").with_status(408);
    }
    response
}
