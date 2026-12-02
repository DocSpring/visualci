//! Live updates between replicas (sc-8897, sc-8900): Postgres LISTEN/NOTIFY, fanned out in each process to whoever is
//! streaming server-sent events (`EventStream`) to a browser or the CLI's `--wait`. No WebSockets and no broadcaster
//! service: the database every replica already shares carries the signal.
//!
//! - [`notify`] sends a topic, such as `build:42`. Inside a transaction, Postgres delivers it on commit, so nobody is
//!   told about a change they can't read yet.
//! - [`subscribe`] gets every topic sent from now on, from any replica. One connection per process LISTENs; it starts
//!   with the first subscriber and reconnects by itself after an error.
//! - A notification only says "look again": the stream's handler reads the current state, so a missed one costs a
//!   moment, never a wrong answer, and payloads never carry data a subscriber mightn't be allowed to see.
//!
//! [`CheckLive`] sends itself a notification every minute and pushes `VISUALCI_LIVE_HEARTBEAT` only when it arrives,
//! so a listener that's connected but deaf fails the heartbeat.

use std::sync::OnceLock;
use std::time::Duration;

use laravel::db;
use laravel::queue::{Queueable, job};
use laravel::schedule::{self, Schedule};
use tokio::sync::broadcast;

/// The one Postgres channel; topics travel as its payloads.
pub const CHANNEL: &str = "visualci_live";

/// Where the listener connects: the application's database.
#[derive(Clone, laravel::config::Section)]
pub struct LiveDatabase {
    #[env("DATABASE_URL")]
    pub url: Option<String>,
}

/// Tell every replica's subscribers that `topic` changed (`build:42`, `project:7`). On commit, inside a transaction.
///
/// # Errors
/// On a database error.
pub async fn notify(topic: &str) -> laravel::Result<()> {
    db::query!("SELECT pg_notify({CHANNEL}, {topic})").statement().await?;
    Ok(())
}

static HUB: OnceLock<broadcast::Sender<String>> = OnceLock::new();

/// Every topic sent from now on. The first call starts this process's listener on `database_url`.
pub fn subscribe(database_url: &str) -> broadcast::Receiver<String> {
    HUB.get_or_init(|| {
        let (tx, _) = broadcast::channel(1024);
        tokio::spawn(listen(database_url.to_string(), tx.clone()));
        tx
    })
    .subscribe()
}

/// LISTEN, forwarding each payload; on any error wait a moment and connect again, for as long as the process runs.
async fn listen(url: String, tx: broadcast::Sender<String>) {
    let mut wait = Duration::from_millis(500);
    loop {
        match sqlx::postgres::PgListener::connect(&url).await {
            Ok(mut listener) => match listener.listen(CHANNEL).await {
                Ok(()) => {
                    wait = Duration::from_millis(500);
                    loop {
                        match listener.recv().await {
                            // No subscribers right now is fine: `send` only fails then
                            Ok(n) => drop(tx.send(n.payload().to_string())),
                            Err(e) => {
                                tracing::warn!(error = %e, "live updates: the listener lost its connection");
                                break;
                            }
                        }
                    }
                }
                Err(e) => tracing::warn!(error = %e, "live updates: LISTEN failed"),
            },
            Err(e) => tracing::warn!(error = %e, "live updates: can't connect"),
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(30));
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

/// Every minute: notify a probe topic and check this process's listener hears it, then push the heartbeat.
#[derive(Queueable, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CheckLive;

#[job]
impl CheckLive {
    async fn handle(self, database: laravel::config::Section<LiveDatabase>) -> laravel::Result<()> {
        let Some(url) = database.url.as_deref().filter(|u| !u.is_empty()) else { return Ok(()) };
        let mut rx = subscribe(url);
        let probe = format!("probe:{}", laravel::str::random(12));
        let sent = notify(&probe).await;
        let health = match sent {
            Err(e) => Err(e.to_string()),
            Ok(()) if arrives(&mut rx, &probe, Duration::from_secs(10)).await => Ok(()),
            Ok(()) => Err("a notification didn't arrive within 10 seconds".to_string()),
        };
        crate::heartbeat::push("VISUALCI_LIVE_HEARTBEAT", health.clone()).await;
        health.map_err(laravel::Error::msg)
    }
}

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.job(CheckLive).every_minute().without_overlapping();
}
