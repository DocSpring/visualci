//! `Server-Timing` on the web app's API answers (`/api/ui/...`, not its live streams), so a browser's network panel
//! shows where a slow read spent its time (sc-11292):
//!
//! - `app`: the whole request on the server, from before the session is read to after it is written.
//! - `db`: the time the database took to run its queries, with how many in `desc`.
//! - `pool`: the time those queries waited for a pooled connection.
//! - `github`: how many GitHub calls it made, in `desc` (`forge::calls`).
//!
//! What's left of `app` is the server's own work and its waits on anything else. Queries in tasks the request spawns
//! aren't counted, the framework's transaction commits among them.

use std::panic::Location;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::HeaderValue;
use laravel::http::{Next, Request, Response, middleware};

#[derive(Default)]
struct Timing {
    queries: u32,
    db: Duration,
    pool: Duration,
    /// Where each query still running in this request was made, and when it asked for its connection. A query that
    /// fails is never heard of again, and a transaction's begin and end are heard of without asking: each query that
    /// ends takes the newest entry made where it was.
    asked: Vec<(&'static Location<'static>, Instant)>,
}

tokio::task_local! {
    static TIMING: Arc<Mutex<Timing>>;
}

fn with(f: impl FnOnce(&mut Timing)) {
    let _ = TIMING.try_with(|t| f(&mut t.lock().unwrap_or_else(PoisonError::into_inner)));
}

/// Count every query's time towards the request that runs it. Once, as the application boots.
pub fn listen(db: &laravel::db::DatabaseManager) {
    db.before_executing(|query| {
        let location = query.location;
        with(|t| t.asked.push((location, Instant::now())));
        Ok(())
    });
    db.listen(|query| {
        let elapsed: Duration = *query.elapsed;
        with(|t| {
            t.queries += 1;
            t.db += elapsed;
            if let Some(i) = t.asked.iter().rposition(|(at, _)| *at == query.location) {
                let (_, asked) = t.asked.remove(i);
                t.pool += asked.elapsed().saturating_sub(elapsed);
            }
        });
    });
}

/// The header's value: milliseconds, to a tenth.
fn header(app: Duration, t: &Timing, github: u32) -> String {
    let ms = |d: Duration| format!("{:.1}", d.as_secs_f64() * 1000.0);
    format!(
        "app;dur={}, db;dur={};desc=\"{} queries\", pool;dur={}, github;desc=\"{github} calls\"",
        ms(app),
        ms(t.db),
        t.queries,
        ms(t.pool),
    )
}

/// The web app's API answers: their `Server-Timing`.
#[middleware]
pub async fn server_timing(request: Request, next: Next) -> Response {
    let path = request.path();
    if !path.starts_with("/api/ui/") || path.starts_with("/api/ui/live/") {
        return next.run(request).await;
    }
    let started = Instant::now();
    let timing = Arc::new(Mutex::new(Timing::default()));
    let mut response = TIMING.scope(timing.clone(), next.run(request)).await;
    let value = header(
        started.elapsed(),
        &timing.lock().unwrap_or_else(PoisonError::into_inner),
        crate::forge::calls::so_far(),
    );
    if let Ok(v) = HeaderValue::from_str(&value) {
        response.headers_mut().insert("server-timing", v);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_names_each_part_in_milliseconds() {
        let t =
            Timing { queries: 4, db: Duration::from_micros(3_250), pool: Duration::from_millis(120), asked: vec![] };
        assert_eq!(
            header(Duration::from_micros(151_040), &t, 1),
            "app;dur=151.0, db;dur=3.2;desc=\"4 queries\", pool;dur=120.0, github;desc=\"1 calls\""
        );
    }
}
