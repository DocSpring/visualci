//! Errors reach Sentry: every failure Laravel logs at error level goes through Sentry's tracing layer (lib.rs), so a
//! production 500 shows up there and not only in the pod's log. Its own test binary: Sentry's hub and the tracing
//! subscriber are per process.

use laravel::testing::prelude::*;

#[laravel::test(app = app::testing::create_without_test_logs)]
async fn an_error_the_app_logs_reaches_sentry(app: Application) -> laravel::Result<()> {
    // `run` installs the logger for every command; a test application doesn't, so install it as `run` does.
    let _logging = app.init_logging().expect("the logger installs");
    let events = sentry::test::with_captured_events(|| {
        tracing::warn!("a warning stays in the log");
        tracing::error!(build = 7, "the first build's request failed");
    });
    assert_eq!(events.len(), 1, "only the error: {events:?}");
    let message = events[0].message.clone().or_else(|| events[0].logentry.as_ref().map(|l| l.message.clone()));
    assert!(message.is_some_and(|m| m.contains("the first build's request failed")), "{:?}", events[0]);
    Ok(())
}
