//! The application as tests run it.
//!
//! Each test borrows its own copy of the test database (`<name>_1`, `<name>_2`, …), built from the migrations, and
//! runs in a transaction that's rolled back. The database is `VISUALCI_APP_TEST_DATABASE_URL`, else CI's: on a shared
//! build machine, give each checkout its own name so agents' tests don't share copies.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

const CI_DATABASE: &str = "postgres://visualci:visualci@127.0.0.1:55433/visualci_app_test";

pub fn create() -> Application {
    configure().create()
}

/// The test database: `VISUALCI_APP_TEST_DATABASE_URL`, else CI's.
#[must_use]
pub fn database_url() -> String {
    std::env::var("VISUALCI_APP_TEST_DATABASE_URL").unwrap_or_else(|_| CI_DATABASE.to_string())
}

pub fn configure() -> ApplicationBuilder {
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
            // The test blob store: RustFS in CI, MinIO on a development machine, both on port 59000.
            ("VISUALCI_S3_ENDPOINT", "http://127.0.0.1:59000"),
            ("VISUALCI_S3_BUCKET", "visualci-test"),
            ("VISUALCI_S3_ACCESS_KEY_ID", "visualci"),
            ("VISUALCI_S3_SECRET_ACCESS_KEY", "visualci-dev-secret"),
            ("APP_URL", "https://app.visualci.test"),
            ("VISUALCI_RENDERER_TOKEN", "renderer-test-token"),
            ("VISUALCI_RENDERER_VERSION", "1"),
            ("VISUALCI_METRICS_TOKEN", "metrics-test-token"),
        ])
        .with_env("DATABASE_URL", url)
        .refresh_database()
}

/// Rows most tests need: an organization, a project in it, and a member.
pub mod fixtures {
    use laravel::model::create;

    use crate::models::{Membership, Organization, Project, User};

    /// # Errors
    /// On a database error.
    pub async fn organization(slug: &str) -> laravel::Result<Organization> {
        create!(Organization { pid: laravel::str::uuid7(), slug: slug, name: slug }).await
    }

    /// # Errors
    /// On a database error.
    pub async fn project(organization: &Organization, slug: &str) -> laravel::Result<Project> {
        create!(Project { pid: laravel::str::uuid7(), organization_id: organization.id, slug: slug, name: slug }).await
    }

    /// The blob store, with its bucket made. Fails, naming the store, when it isn't running: a test never skips.
    ///
    /// # Errors
    /// When the store (`VISUALCI_S3_ENDPOINT`, RustFS or MinIO on port 59000 in development and CI) isn't reachable.
    pub async fn blob_store() -> laravel::Result<crate::storage::BlobStore> {
        let store = crate::storage::BlobStore::current().await?;
        store.ensure_bucket().await.map_err(|e| {
            laravel::Error::msg(format!(
                "the blob store isn't reachable (VISUALCI_S3_ENDPOINT, RustFS or MinIO on 127.0.0.1:59000 in CI): {e}"
            ))
        })?;
        Ok(store)
    }

    /// `role` is `admin`, `member` or `read`.
    ///
    /// # Errors
    /// On a database error.
    pub async fn member(organization: &Organization, user: &User, role: &str) -> laravel::Result<Membership> {
        create!(Membership { organization_id: organization.id, user_id: user.id, role: role, source: "created" }).await
    }
}
