//! The application as tests run it.
//!
//! Each test borrows its own copy of the test database (`<name>_1`, `<name>_2`, …), built from the migrations, and
//! runs in a transaction that's rolled back. The database is `VISUALCI_APP_TEST_DATABASE_URL`, else CI's: on a shared
//! build machine, give each checkout its own name so agents' tests don't share copies.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

const CI_DATABASE: &str = "postgres://visualci:visualci@127.0.0.1:55433/visualci_app_test";
const CI_S3_ENDPOINT: &str = "http://127.0.0.1:59000";

pub fn create() -> Application {
    configure().create()
}

/// The test database: `VISUALCI_APP_TEST_DATABASE_URL`, else CI's.
#[must_use]
pub fn database_url() -> String {
    std::env::var("VISUALCI_APP_TEST_DATABASE_URL").unwrap_or_else(|_| CI_DATABASE.to_string())
}

/// The test blob store: `VISUALCI_APP_TEST_S3_ENDPOINT`, else CI's (RustFS on port 59000).
#[must_use]
pub fn s3_endpoint() -> String {
    std::env::var("VISUALCI_APP_TEST_S3_ENDPOINT").unwrap_or_else(|_| CI_S3_ENDPOINT.to_string())
}

/// Warnings and errors the app logs (a request that failed with a 500 says why) go to the test's output, which shows when
/// a test fails. Set once for the test process.
fn log_to_test_output() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .with_test_writer()
            .with_target(false)
            .with_ansi(false)
            .try_init();
    });
}

pub fn configure() -> ApplicationBuilder {
    log_to_test_output();
    configure_without_test_logs()
}

/// A test application that leaves the process's tracing subscriber alone, for a test that installs the app's own logger
/// (`tests/sentry.rs`): with [`configure`]'s test logger installed first, the app's can't be.
pub fn create_without_test_logs() -> Application {
    configure_without_test_logs().create()
}

/// [`create_without_test_logs`]'s builder, for such a test that adds routes of its own.
pub fn configure_without_test_logs() -> ApplicationBuilder {
    let url = database_url();
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "true"),
            ("BCRYPT_ROUNDS", "4"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "database"),
            ("FEATURE_STORE", "memory"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            // Production queues on the database and runs jobs on its worker; tests run them inline
            ("QUEUE_CONNECTION", "sync"),
            // Sessions and the cache in Postgres, as production keeps them
            ("SESSION_DRIVER", "database"),
            ("WORKFLOW_STORE", "memory"),
            ("DB_CONNECTION", "pgsql"),
            // Each test has its own application and pool, and the whole suite is one binary whose tests boot at once:
            // at the default 10 connections each, a CI runner's threads asked Postgres for more than its 100 and tests
            // failed at boot with "pool timed out" (sc-9385). A test needs a few at most.
            ("DB_MAX_CONNECTIONS", "4"),
            // A test's app waits up to 30 seconds for a connection, not production's 5. The suite's test binaries all
            // start at once, each building its database copies, and on a loaded CI runner Postgres took 18 seconds per
            // CREATE DATABASE: apps booting beside them failed with "pool timed out" (run 49020609798, sc-11988).
            ("VISUALCI_DB_ACQUIRE_TIMEOUT", "30"),
            ("VISUALCI_S3_BUCKET", "visualci-test"),
            ("VISUALCI_S3_ACCESS_KEY_ID", "visualci"),
            ("VISUALCI_S3_SECRET_ACCESS_KEY", "visualci-dev-secret"),
            ("APP_URL", "https://app.visualci.test"),
            ("VISUALCI_RENDERER_TOKEN", "renderer-test-token"),
            ("VISUALCI_RENDERER_VERSION", "1"),
            ("VISUALCI_METRICS_TOKEN", "metrics-test-token"),
            // The gallery's per-address limit counts per process, and every test's requests come from one address:
            // the suite's gallery and badge tests together passed 120 a minute and got 429s (#789).
            ("VISUALCI_GALLERY_PER_MINUTE", "1000000"),
        ])
        .with_env("DATABASE_URL", url)
        .with_env("VISUALCI_S3_ENDPOINT", s3_endpoint())
        .refresh_database()
}

/// Rows most tests need: an organization, a project in it, and a member.
pub mod fixtures {
    /// A phone-like screenshot: rows of text-like noise on a plain background, which PNG keeps losslessly and a WebP
    /// shrinks (the gallery's thumbnail tests).
    ///
    /// # Panics
    /// If the PNG can't be written.
    #[must_use]
    pub fn busy_png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(width, height, |x, y| {
            let ink = (y / 12) % 3 != 2 && (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 7 < 3;
            if ink { image::Rgb([30, 30, (x % 64) as u8]) } else { image::Rgb([250, 250, 250]) }
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).expect("a PNG");
        out.into_inner()
    }

    use laravel::model::create;

    use crate::models::{Membership, Organization, Project, User};

    /// # Errors
    /// On a database error.
    pub async fn organization(slug: &str) -> laravel::Result<Organization> {
        // New projects start exact, as in every organization made before the per-kind defaults
        create!(Organization { pid: laravel::str::uuid7(), slug: slug, name: slug, project_threshold: Some(0.0) }).await
    }

    /// # Errors
    /// On a database error.
    pub async fn project(organization: &Organization, slug: &str) -> laravel::Result<Project> {
        // Exact, as every project made before the per-kind defaults was: a test of the defaults unsets them
        create!(Project {
            pid: laravel::str::uuid7(),
            organization_id: organization.id,
            slug: slug,
            name: slug,
            threshold: Some(0.0),
            ignore_anti_aliasing: Some(false),
        })
        .await
    }

    /// A project token for `project`, named CI; returns the token.
    ///
    /// # Errors
    /// On a database error.
    pub async fn project_token(project: &Project) -> laravel::Result<String> {
        let (id, token) = (project.id, format!("vci_{}", laravel::str::uuid7().simple()));
        let hash = crate::models::token_hash(&token);
        laravel::db::query!(
            "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
             VALUES ({id}, 'CI', {hash}, 'vci_ab', now(), now())"
        )
        .insert()
        .await?;
        Ok(token)
    }

    /// The blob store, with its bucket made. Fails, naming the store, when it isn't running: a test never skips.
    ///
    /// # Errors
    /// When the store (`VISUALCI_APP_TEST_S3_ENDPOINT`, else RustFS on port 59000 as in CI) isn't reachable.
    pub async fn blob_store() -> laravel::Result<crate::storage::BlobStore> {
        // Made once per test process, not by every test: the tests in one binary start together, and a bucket many of
        // them created at once on a fresh RustFS went missing under their first uploads (NoSuchBucket; #217, run
        // 47389263799).
        static BUCKET: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
        let store = crate::storage::BlobStore::current().await?;
        BUCKET
            .get_or_try_init(|| async {
                store.ensure_bucket().await.map_err(|e| {
                    laravel::Error::msg(format!(
                        "the blob store isn't reachable (VISUALCI_APP_TEST_S3_ENDPOINT, else RustFS on 127.0.0.1:59000 as \
                         in CI): {e}"
                    ))
                })
            })
            .await?;
        Ok(store)
    }

    /// PUT `bytes` to a presigned upload URL as the CLI does (client.rs): a 429 or a 5xx from the store (RustFS
    /// answers 503 under load, as S3 does with SlowDown) is tried again with a jittered backoff, each retry printed, up
    /// to six tries; the last answer is returned, for the test to assert on (main's run 48306593053: two reruns tests
    /// failed on one 503 at once).
    ///
    /// # Panics
    /// When the store can't be reached.
    pub async fn upload(url: &str, content_type: &str, bytes: Vec<u8>) -> reqwest::Response {
        const TRIES: u32 = 6;
        let client = reqwest::Client::new();
        let mut attempt = 1;
        loop {
            let put = client.put(url).header("content-type", content_type).body(bytes.clone()).send().await;
            let put = put.expect("an upload");
            let status = put.status();
            let retryable = status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error();
            if !retryable || attempt == TRIES {
                return put;
            }
            eprintln!("PUT {url} (try {attempt}): HTTP {status}; trying again");
            // 0.5 s doubling, plus up to half again at random so tests that failed together don't retry together.
            let wait = 500u64 << (attempt - 1);
            let jitter = u64::from(laravel::str::uuid7().as_bytes()[15]) * wait / 2 / 255;
            tokio::time::sleep(std::time::Duration::from_millis(wait + jitter)).await;
            attempt += 1;
        }
    }

    /// `role` is `admin`, `member` or `read`.
    ///
    /// # Errors
    /// On a database error.
    pub async fn member(organization: &Organization, user: &User, role: &str) -> laravel::Result<Membership> {
        create!(Membership { organization_id: organization.id, user_id: user.id, role: role, source: "created" }).await
    }

    /// A user named `name`, with a verified email no other test uses.
    ///
    /// # Errors
    /// On a database error.
    pub async fn person(name: &str) -> laravel::Result<User> {
        user(name, &format!("{}@example.com", laravel::str::uuid7())).await
    }

    /// A user with this name and verified email: the outbox emails only verified addresses.
    ///
    /// # Errors
    /// On a database error.
    pub async fn user(name: &str, email: &str) -> laravel::Result<User> {
        create!(User {
            pid: laravel::str::uuid7(),
            name: name,
            email: email,
            email_verified_at: Some(laravel::now()),
            staff: false
        })
        .await
    }
}
