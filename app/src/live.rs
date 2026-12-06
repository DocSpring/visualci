//! Live updates between replicas (sc-8897, sc-8900): Postgres LISTEN/NOTIFY, fanned out in each process to whoever is
//! streaming server-sent events (`EventStream`) to a browser or the CLI's `--wait`. No WebSockets and no broadcaster
//! service: the database every replica already shares carries the signal.
//!
//! - [`notify`] sends a topic, such as `build:42`. Inside a transaction, Postgres delivers it on commit, so nobody is
//!   told about a change they can't read yet.
//! - [`subscribe`] gets every topic sent from now on, from any replica. One connection per process LISTENs; it starts
//!   with the first subscriber.
//! - A notification only says "look again": the stream's handler reads the current state, so payloads never carry data
//!   a subscriber mightn't be allowed to see. Whenever notifications may have been missed, subscribers get
//!   [`EVERYTHING`] and must re-read everything they show: after the listener (re)connects, and when a subscriber falls
//!   behind (`RecvError::Lagged`).
//! - Each process checks its own listener every minute: it notifies a probe topic over a separate connection and, when
//!   the probe doesn't come back within ten seconds (a half-open connection that hears nothing), restarts the listener.
//!   [`healthy`] says whether the last probe came back, for the process's health check; [`CheckLive`] pushes
//!   `VISUALCI_LIVE_HEARTBEAT` from the queue worker the same way.
//!
//! The connection must reach Postgres directly or through a session-mode pooler: LISTEN doesn't work through a
//! transaction-mode PgBouncer.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use sqlx::Connection;
use tokio::sync::{broadcast, watch};

/// The one Postgres channel; topics travel as its payloads.
pub const CHANNEL: &str = "visualci_live";
/// What subscribers get when they may have missed something: re-read everything.
pub const EVERYTHING: &str = "*";
/// Postgres refuses payloads of 8000 bytes or more; topics are far shorter.
pub const MAX_TOPIC: usize = 1000;
/// How often each process probes its listener, and how long a probe may take.
const PROBE_EVERY: Duration = Duration::from_secs(60);
const PROBE_WITHIN: Duration = Duration::from_secs(10);

/// Where the listener connects: the application's database, as its URL (`DATABASE_URL`).
#[must_use]
pub fn database_url(config: &laravel::config::Config) -> Option<String> {
    let database = &config.database;
    match &database.connections.get(&database.default)?.source {
        laravel::config::database::Source::Url(url) if !url.is_empty() => Some(url.clone()),
        _ => None,
    }
}

/// Tell every replica's subscribers that `topic` changed (`build:42`, `project:7`). On commit, inside a transaction.
///
/// # Errors
/// On a database error, or a topic longer than [`MAX_TOPIC`].
pub async fn notify(topic: &str) -> laravel::Result<()> {
    if topic.len() > MAX_TOPIC {
        return Err(laravel::Error::msg(format!("a live topic of {} bytes; topics name what changed", topic.len())));
    }
    db::query!("SELECT pg_notify({CHANNEL}, {topic})").statement().await?;
    Ok(())
}

struct Hub {
    tx: broadcast::Sender<String>,
    ready: watch::Receiver<bool>,
    /// When the listener started (Unix seconds).
    started: i64,
}

static HUB: OnceLock<Hub> = OnceLock::new();
/// When this process's last probe came back (Unix seconds); 0 before the first.
static LAST_PROBE_OK: AtomicI64 = AtomicI64::new(0);

fn hub(database_url: &str) -> &'static Hub {
    HUB.get_or_init(|| {
        let (tx, _) = broadcast::channel(1024);
        let (ready_tx, ready) = watch::channel(false);
        tokio::spawn(supervise(database_url.to_string(), tx.clone(), ready_tx));
        Hub { tx, ready, started: unix_seconds() }
    })
}

/// Every topic sent from now on. The first call starts this process's listener on `database_url`.
pub fn subscribe(database_url: &str) -> broadcast::Receiver<String> {
    hub(database_url).tx.subscribe()
}

/// Wait up to `within` for this process's listener to be LISTENing. `false` when it isn't by then.
pub async fn ready(database_url: &str, within: Duration) -> bool {
    let mut ready = hub(database_url).ready.clone();
    tokio::time::timeout(within, ready.wait_for(|r| *r)).await.is_ok_and(|r| r.is_ok())
}

/// Whether this process's listener answered its last probe within the last three minutes.
#[must_use]
pub fn healthy() -> bool {
    let last = LAST_PROBE_OK.load(Ordering::Relaxed);
    last > 0 && unix_seconds() - last < 180
}

/// This process's listener, for `/status`: `idle` before anything subscribed (nothing to hear yet), `starting` in its
/// first three minutes before a probe came back, `ok` while probes come back, `stale` when none has for three minutes
/// (streams then hear nothing, and pages and `--wait` fall back on their own reads).
#[must_use]
pub fn listener_state() -> &'static str {
    let Some(hub) = HUB.get() else { return "idle" };
    if healthy() {
        "ok"
    } else if LAST_PROBE_OK.load(Ordering::Relaxed) == 0 && unix_seconds() - hub.started < 180 {
        "starting"
    } else {
        "stale"
    }
}

/// Now, in Unix seconds, from the system clock: the hub and its probes run in tasks of their own, outside any request,
/// where Laravel's clock isn't set (calling Laravel's `now` there panics: on 3 Dec 2026 that killed the listener on
/// its first probe, and /status read `stale`). Everything about the probe uses this clock.
fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The topic of a project's builds list: a build was created, or one of its builds changed.
#[must_use]
pub fn project_topic(project_id: i64) -> String {
    format!("project:{project_id}")
}

/// The topic of one build: its state, review, counts or snapshots changed.
#[must_use]
pub fn build_topic(build_id: i64) -> String {
    format!("build:{build_id}")
}

/// Tell every replica's streams that a project's builds changed, and the build itself when there's one. Best effort: a
/// stream that misses it says so on its next reconnection, which starts with the current state.
pub async fn tell(project_id: i64, build_id: Option<i64>) {
    for topic in build_id.map(build_topic).into_iter().chain([project_topic(project_id)]) {
        if let Err(e) = notify(&topic).await {
            tracing::warn!(error = %e, project_id, ?build_id, "live updates: couldn't notify the streams");
        }
    }
}

/// Keep a listener running, restarting it when it stops or when a probe doesn't come back.
async fn supervise(url: String, tx: broadcast::Sender<String>, ready: watch::Sender<bool>) {
    loop {
        let listener = tokio::spawn(listen(url.clone(), tx.clone(), ready.clone()));
        let mut probes = tokio::time::interval(PROBE_EVERY);
        probes.tick().await;
        loop {
            probes.tick().await;
            if listener.is_finished() {
                break;
            }
            if probe(&url, &tx).await {
                LAST_PROBE_OK.store(unix_seconds(), Ordering::Relaxed);
            } else {
                tracing::warn!("live updates: a probe didn't come back; restarting the listener");
                break;
            }
        }
        listener.abort();
        let _ = ready.send(false);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// LISTEN, forwarding each payload. Tells subscribers to re-read everything after each (re)connection, since
/// notifications sent meanwhile are gone. Returns when the connection can't be used; `supervise` starts it again.
async fn listen(url: String, tx: broadcast::Sender<String>, ready: watch::Sender<bool>) {
    let mut wait = Duration::from_millis(500);
    loop {
        let connected = match sqlx::postgres::PgListener::connect(&url).await {
            Ok(mut listener) => match listener.listen(CHANNEL).await {
                Ok(()) => {
                    wait = Duration::from_millis(500);
                    let _ = ready.send(true);
                    let _ = tx.send(EVERYTHING.to_string());
                    loop {
                        match listener.try_recv().await {
                            // No subscribers right now is fine: `send` only fails then
                            Ok(Some(n)) => drop(tx.send(n.payload().to_string())),
                            // The connection dropped and sqlx reconnected and LISTENs again: anything sent in between
                            // is lost
                            Ok(None) => drop(tx.send(EVERYTHING.to_string())),
                            Err(e) => {
                                tracing::warn!(error = %e, "live updates: the listener failed");
                                break;
                            }
                        }
                    }
                    true
                }
                Err(e) => {
                    tracing::warn!(error = %e, "live updates: LISTEN failed");
                    false
                }
            },
            Err(e) => {
                tracing::warn!(error = %e, "live updates: can't connect");
                false
            }
        };
        let _ = ready.send(false);
        if connected {
            return;
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(30));
    }
}

/// Notify a fresh probe topic over a connection of its own and wait for this process's listener to hear it.
async fn probe(url: &str, tx: &broadcast::Sender<String>) -> bool {
    let mut rx = tx.subscribe();
    let topic = format!("probe:{}", laravel::str::random(12));
    let sent = async {
        let mut connection = sqlx::PgConnection::connect(url).await?;
        sqlx::query("SELECT pg_notify($1, $2)").bind(CHANNEL).bind(&topic).execute(&mut connection).await?;
        connection.close().await
    };
    match sent.await {
        Ok(()) => arrives(&mut rx, &topic, PROBE_WITHIN).await,
        Err(e) => {
            tracing::warn!(error = %e, "live updates: the probe couldn't be sent");
            false
        }
    }
}

/// Wait up to `within` for `topic` on `rx`, skipping others. `false` when it doesn't come (or the hub closed).
pub async fn arrives(rx: &mut broadcast::Receiver<String>, topic: &str, within: Duration) -> bool {
    tokio::time::timeout(within, async {
        loop {
            match rx.recv().await {
                Ok(t) if t == topic => return true,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return false,
            }
        }
    })
    .await
    .unwrap_or(false)
}

/// Every minute in the queue worker: wait for its listener to be ready, notify a probe topic through the application's
/// database, check the listener hears it, and push the heartbeat.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CheckLive;

#[job]
impl CheckLive {
    async fn handle(self) -> laravel::Result<()> {
        let Some(url) = database_url(&laravel::config()) else { return Ok(()) };
        let url = url.as_str();
        let mut rx = subscribe(url);
        let health = if ready(url, PROBE_WITHIN).await {
            let probe = format!("probe:{}", laravel::str::random(12));
            match notify(&probe).await {
                Err(e) => Err(e.to_string()),
                Ok(()) if arrives(&mut rx, &probe, PROBE_WITHIN).await => Ok(()),
                Ok(()) => Err("a notification didn't arrive within 10 seconds".to_string()),
            }
        } else {
            Err("the listener isn't LISTENing".to_string())
        };
        crate::heartbeat::push(crate::heartbeat::Heartbeat::Live, health.clone()).await;
        health.map_err(laravel::Error::msg)
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(CheckLive).every_minute().without_overlapping().blocking();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The probe's bookkeeping runs in the listener's own task, outside the application: it must not need Laravel's
    /// clock (a plain test has no application, as that task has none).
    #[test]
    fn probe_health_needs_no_application_context() {
        LAST_PROBE_OK.store(unix_seconds(), Ordering::Relaxed);
        assert!(healthy());
        LAST_PROBE_OK.store(unix_seconds() - 600, Ordering::Relaxed);
        assert!(!healthy());
        LAST_PROBE_OK.store(0, Ordering::Relaxed);
        assert!(!healthy());
    }
}
