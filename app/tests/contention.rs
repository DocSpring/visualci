//! Writers that collide on the same rows (`storage::texts::rows`, `domain::outage::retry_contended`). visualcihq/fop
//! build 8 (9 Dec 2026) compared 67 PDFs at once, and its comparisons upserted overlapping page texts in different
//! orders: Postgres cancelled one with "deadlock detected", and its snapshot failed. Run on connections of their own,
//! outside a test's transaction, whose one pinned connection can't deadlock with itself.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use app::domain::{compare, outage};
use app::storage::texts;
use sqlx::postgres::PgPoolOptions;

/// A database on the test server, by name.
fn on_server(name: &str) -> String {
    let url = app::testing::database_url();
    let server = url.rsplit_once('/').map_or(url.as_str(), |(server, _)| server);
    format!("{server}/{name}")
}

/// The test database's name, without the URL's options.
fn test_database() -> String {
    let url = app::testing::database_url();
    let name = url.rsplit_once('/').map_or("", |(_, name)| name);
    name.split('?').next().unwrap_or(name).to_string()
}

/// A database of these tests' own, `<test database>_contention`, made on first use: the tests' own databases are
/// per-test copies, used inside a transaction, and the server's `postgres` database lets only its owner create tables
/// from Postgres 15 on (docspring-dev's, where both tests failed with "permission denied for schema public", 9 Dec
/// 2026). The role that makes this one owns it, so it may.
async fn database() -> String {
    static MADE: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
    MADE.get_or_init(|| async {
        let name = format!("{}_contention", test_database());
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect(&on_server("postgres"))
            .await
            .unwrap_or_else(|e| panic!("the test server's Postgres ({}): {e}", on_server("postgres")));
        let exists: Option<i32> = sqlx::query_scalar("SELECT 1 FROM pg_database WHERE datname = $1")
            .bind(&name)
            .fetch_optional(&admin)
            .await
            .expect("pg_database answers");
        if exists.is_none()
            && let Err(e) = sqlx::query(sql(format!("CREATE DATABASE \"{name}\""))).execute(&admin).await
        {
            // Another test process made it meanwhile
            let made = e.as_database_error().and_then(sqlx::error::DatabaseError::code).is_some_and(|c| c == "42P04");
            assert!(made, "the contention tests' database {name}: {e}");
        }
        admin.close().await;
        on_server(&name)
    })
    .await
    .clone()
}

/// The tests' own SQL: table and database names made here, never input.
fn sql(text: String) -> sqlx::AssertSqlSafe<String> {
    sqlx::AssertSqlSafe(text)
}

async fn pool(connections: u32) -> sqlx::PgPool {
    let database = database().await;
    PgPoolOptions::new()
        .max_connections(connections)
        .connect(&database)
        .await
        .unwrap_or_else(|e| panic!("the contention tests' database ({database}): {e}"))
}

/// A table shaped as `texts`, of the test's own.
async fn texts_table(pool: &sqlx::PgPool) -> String {
    let table = format!("texts_contention_{}", laravel::str::uuid7().simple());
    sqlx::query(sql(format!(
        "CREATE TABLE {table} (sha256 text PRIMARY KEY, body text NOT NULL, created_at timestamptz NOT NULL DEFAULT now())"
    )))
    .execute(pool)
    .await
    .expect("the table is created");
    table
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn comparisons_storing_overlapping_texts_at_once_never_deadlock() {
    const WORKERS: usize = 12;
    let pool = pool(u32::try_from(WORKERS).unwrap()).await;
    let table = texts_table(&pool).await;
    // `texts::store`'s upsert, its rows in the order `texts::rows` gives them.
    let upsert = format!(
        "INSERT INTO {table} (sha256, body) SELECT * FROM unnest($1::text[], $2::text[]) \
         ON CONFLICT (sha256) DO UPDATE SET created_at = now() WHERE {table}.created_at < now() - interval '12 hours'"
    );
    let mut failures = Vec::new();
    for round in 0..5 {
        // Every worker stores the same new texts, half of them in reverse, each from its own starting page: the orders
        // a build's documents list overlapping texts in.
        let bodies: Vec<String> = (0..3000).map(|i| format!("round {round}, page text {i}")).collect();
        let barrier = Arc::new(tokio::sync::Barrier::new(WORKERS));
        let mut tasks = Vec::new();
        for worker in 0..WORKERS {
            let mut mine: Vec<&str> = bodies.iter().map(String::as_str).collect();
            mine.rotate_left(worker * 250);
            if worker % 2 == 1 {
                mine.reverse();
            }
            let shas: Vec<String> = mine.iter().map(|b| texts::sha(b)).collect();
            let (keys, values): (Vec<String>, Vec<String>) =
                texts::rows(&shas, &mine).into_iter().map(|(s, b)| (s.to_string(), b.to_string())).unzip();
            let (pool, barrier, upsert) = (pool.clone(), barrier.clone(), upsert.clone());
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                sqlx::query(sql(upsert)).bind(keys).bind(values).execute(&pool).await.map(|_| ())
            }));
        }
        for task in tasks {
            if let Err(e) = task.await.expect("the worker ran") {
                failures.push(format!("round {round}: {e}"));
            }
        }
    }
    let stored: i64 =
        sqlx::query_scalar(sql(format!("SELECT COUNT(*) FROM {table}"))).fetch_one(&pool).await.expect("a count");
    sqlx::query(sql(format!("DROP TABLE {table}"))).execute(&pool).await.expect("the table is dropped");
    assert!(failures.is_empty(), "upserts failed: {failures:?}");
    assert_eq!(stored, 5 * 3000, "each text once");
}

#[test]
fn texts_are_upserted_once_each_in_hash_order() {
    let bodies = ["b", "a", "c", "a", "b"];
    let shas: Vec<String> = bodies.iter().map(|b| texts::sha(b)).collect();
    let rows = texts::rows(&shas, &bodies);
    assert_eq!(rows.len(), 3, "each text once");
    assert!(rows.windows(2).all(|w| w[0].0 < w[1].0), "in hash order: {rows:?}");
    for (sha, body) in rows {
        assert_eq!(sha, texts::sha(body), "each hash with its own text");
    }
}

/// A real deadlock: two transactions, each holding one row and wanting the other's. Postgres cancels one of them.
async fn deadlock() -> laravel::Error {
    let pool = pool(2).await;
    let table = texts_table(&pool).await;
    sqlx::query(sql(format!("INSERT INTO {table} (sha256, body) VALUES ('a', ''), ('b', '')")))
        .execute(&pool)
        .await
        .expect("two rows");
    let (mut first, mut second) = (pool.begin().await.unwrap(), pool.begin().await.unwrap());
    let touch = |row: &str| format!("UPDATE {table} SET body = 'x' WHERE sha256 = '{row}'");
    sqlx::query(sql(touch("a"))).execute(&mut *first).await.unwrap();
    sqlx::query(sql(touch("b"))).execute(&mut *second).await.unwrap();
    let (one, two) = tokio::join!(
        sqlx::query(sql(touch("b"))).execute(&mut *first),
        sqlx::query(sql(touch("a"))).execute(&mut *second)
    );
    let error = match (one, two) {
        (Err(e), Ok(_)) | (Ok(_), Err(e)) => e,
        other => panic!("one of them is cancelled: {other:?}"),
    };
    drop((first, second));
    sqlx::query(sql(format!("DROP TABLE {table}"))).execute(&pool).await.expect("the table is dropped");
    laravel::Error::from(error)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deadlock_runs_the_work_again_and_never_fails_the_snapshot() {
    let cancelled = deadlock().await;
    assert!(outage::contended(&cancelled), "40P01 is contention: {cancelled}");
    assert!(outage::contended(&cancelled.clone().context("comparing a snapshot")), "under context");
    assert!(outage::out_of_reach(&cancelled), "left for the build's retry, not recorded as the snapshot's failure");
    assert!(!outage::contended(&laravel::Error::msg("deadlock detected")), "not its words");
    // What does fail a snapshot: a database error a retry wouldn't get past is ours, not the test's.
    let broken = sqlx::query("SELECT 1 / 0").execute(&pool(1).await).await.expect_err("division by zero");
    let message = compare::failure_message(&laravel::Error::from(broken).context("storing pages"));
    assert!(message.starts_with("VisualCI's server failed to compare this snapshot, not your test: "), "{message}");
    assert!(compare::failure_message(&laravel::Error::msg("no such file")).starts_with("comparison failed: "));
    // A build that fails as a whole says the same (sc-11754)
    let broken = sqlx::query("SELECT 1 / 0").execute(&pool(1).await).await.expect_err("division by zero");
    let message = outage::build_failure_message(&laravel::Error::from(broken).context("settling the build"));
    assert!(message.starts_with("VisualCI's server failed to process this build, not your test: "), "{message}");
    assert_eq!(outage::build_failure_message(&laravel::Error::msg("no such file")), "no such file");

    // Cancelled once, then it succeeds.
    let calls = AtomicU32::new(0);
    let once = std::sync::Mutex::new(Some(cancelled));
    let done = outage::retry_contended(|| {
        calls.fetch_add(1, Ordering::SeqCst);
        let error = once.lock().unwrap().take();
        async move { error.map_or(Ok(42), Err) }
    })
    .await
    .expect("the second try succeeds");
    assert_eq!((done, calls.load(Ordering::SeqCst)), (42, 2));

    // Any other error isn't tried again.
    let calls = AtomicU32::new(0);
    let failed = outage::retry_contended(|| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Err::<(), _>(laravel::Error::msg("the PDF can't be read")) }
    })
    .await;
    assert!(failed.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
