//! Live updates: a topic notified from any connection reaches every subscriber in this process, and only once it's
//! committed. Run against the database itself, outside a test's rolled-back transaction, where NOTIFY never arrives.

use std::time::Duration;

use sqlx::Connection;

/// The test server's `postgres` database: LISTEN and NOTIFY only need both sides on one database, and the tests' own
/// databases are per-test copies.
fn database() -> String {
    let url = std::env::var("VISUALCI_APP_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://loco:loco@127.0.0.1:55433/visualci_app_test".to_string());
    let server = url.rsplit_once('/').map_or(url.as_str(), |(server, _)| server);
    format!("{server}/postgres")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_committed_notification_reaches_subscribers() {
    let url = database();
    let mut rx = app::live::subscribe(&url);
    let mut other = sqlx::PgConnection::connect(&url).await.expect("the test database");
    // Give the listener a moment to LISTEN before anything is sent
    let mut tries = 0;
    loop {
        sqlx::query("SELECT pg_notify($1, 'probe:ready')").bind(app::live::CHANNEL).execute(&mut other).await.unwrap();
        if app::live::arrives(&mut rx, "probe:ready", Duration::from_millis(500)).await {
            break;
        }
        tries += 1;
        assert!(tries < 20, "the listener never started");
    }

    // Inside a transaction: nothing until it commits
    let mut tx = other.begin().await.unwrap();
    sqlx::query("SELECT pg_notify($1, 'build:42')").bind(app::live::CHANNEL).execute(&mut *tx).await.unwrap();
    assert!(!app::live::arrives(&mut rx, "build:42", Duration::from_millis(300)).await, "not before the commit");
    tx.commit().await.unwrap();
    assert!(app::live::arrives(&mut rx, "build:42", Duration::from_secs(5)).await, "after the commit");
}
