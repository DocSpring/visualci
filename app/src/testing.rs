//! The application as tests run it.
//!
//! Each test borrows its own copy of the test database (`<name>_1`, `<name>_2`, …), built from the migrations, and
//! runs in a transaction that's rolled back. The database is `VISUALCI_APP_TEST_DATABASE_URL`, else CI's: on a shared
//! build machine, give each checkout its own name so agents' tests don't share copies.

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

const CI_DATABASE: &str = "postgres://loco:loco@127.0.0.1:55433/visualci_app_test";

pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    let url = std::env::var("VISUALCI_APP_TEST_DATABASE_URL").unwrap_or_else(|_| CI_DATABASE.to_string());
    crate::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "testing"),
            ("APP_DEBUG", "true"),
            ("BCRYPT_ROUNDS", "4"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "memory"),
            ("FEATURE_STORE", "memory"),
            ("MAIL_MAILER", "log"),
            ("OTEL_SDK_DISABLED", "true"),
            ("QUEUE_CONNECTION", "sync"),
            ("SESSION_DRIVER", "memory"),
            ("WORKFLOW_STORE", "memory"),
            ("DB_CONNECTION", "pgsql"),
        ])
        .with_env("DATABASE_URL", url)
        .refresh_database()
}
