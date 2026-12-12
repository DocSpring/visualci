//! Live updates: a topic notified from any connection reaches every subscriber in this process, and only once it's
//! committed. Run against the database itself, outside a test's rolled-back transaction, where NOTIFY never arrives.

use std::time::Duration;

use sqlx::Connection;

/// The test server's `postgres` database: LISTEN and NOTIFY only need both sides on one database, and the tests' own
/// databases are per-test copies.
fn database() -> String {
    let url = app::testing::database_url();
    let server = url.rsplit_once('/').map_or(url.as_str(), |(server, _)| server);
    format!("{server}/postgres")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_committed_notification_reaches_subscribers() {
    let url = database();
    let mut rx = app::live::subscribe(&url);
    // 30 s: the listener connects while the suite's other binaries build their database copies, which took a loaded
    // CI runner's Postgres past 10 (run 49020609798)
    assert!(app::live::ready(&url, Duration::from_secs(30)).await, "the listener LISTENs");
    // Connecting tells subscribers to re-read everything, since anything sent before is gone
    assert!(app::live::arrives(&mut rx, app::live::EVERYTHING, Duration::from_secs(5)).await);
    let mut other = sqlx::PgConnection::connect(&url).await.expect("the test database");

    // Inside a transaction: nothing until it commits
    let mut tx = other.begin().await.unwrap();
    sqlx::query("SELECT pg_notify($1, 'build:42')").bind(app::live::CHANNEL).execute(&mut *tx).await.unwrap();
    assert!(!app::live::arrives(&mut rx, "build:42", Duration::from_millis(300)).await, "not before the commit");
    tx.commit().await.unwrap();
    assert!(app::live::arrives(&mut rx, "build:42", Duration::from_secs(5)).await, "after the commit");
}
