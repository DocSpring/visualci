//! Errors reach Sentry: every failure Laravel logs at error level goes through Sentry's tracing layer (lib.rs), so a
//! production 500 shows up there and not only in the pod's log, and one logged in a queued job names the job
//! (reporting.rs). Its own test binary: Sentry's hub and the tracing subscriber are per process.

use std::sync::{Arc, Once};

use laravel::queue::{Queueable, job};
use laravel::testing::prelude::*;
use sentry::SentryFutureExt as _;

/// `run` installs the logger for every command; a test application doesn't, so install it as `run` does, once for the
/// process (the logger is the process's tracing subscriber).
fn install_logging(app: &Application) {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| std::mem::forget(app.init_logging().expect("the logger installs")));
}

fn message(event: &sentry::protocol::Event<'_>) -> String {
    event.message.clone().or_else(|| event.logentry.as_ref().map(|l| l.message.clone())).unwrap_or_default()
}

#[laravel::test(app = app::testing::create_without_test_logs)]
async fn an_error_the_app_logs_reaches_sentry(app: Application) -> laravel::Result<()> {
    install_logging(&app);
    let events = sentry::test::with_captured_events(|| {
        tracing::warn!("a warning stays in the log");
        tracing::error!(build = 7, "the first build's request failed");
    });
    assert_eq!(events.len(), 1, "only the error: {events:?}");
    assert!(message(&events[0]).contains("the first build's request failed"), "{:?}", events[0]);
    assert!(!events[0].tags.contains_key("job"), "no job: {:?}", events[0].tags);
    Ok(())
}

/// A job that logs a failure only it knows about, as Laravel's worker logs a timeout inside the job's span.
#[derive(Queueable)]
struct LogsAFailure {
    project_id: i64,
}

#[job(name = "test.logs_a_failure")]
impl LogsAFailure {
    async fn handle(self) -> laravel::Result<()> {
        tracing::error!(project_id = self.project_id, "the job ran longer than its timeout of 1m");
        Ok(())
    }
}

/// VISUALCI-PROD-SERVER-5: "the job ran longer than its timeout of 1m" didn't say which job. An error logged while a
/// job runs carries the job's name (in the message and as a tag), its id and its attempt.
#[laravel::test(app = app::testing::create_without_test_logs)]
async fn an_error_logged_in_a_queued_job_names_the_job(app: Application) -> laravel::Result<()> {
    install_logging(&app);
    let transport = sentry::test::TestTransport::new();
    let mut options = sentry::ClientOptions::new();
    options.dsn = Some("https://public@sentry.invalid/1".parse().expect("a DSN"));
    options.transport = Some(Arc::new(transport.clone()));
    let hub = Arc::new(sentry::Hub::new(Some(Arc::new(options.into())), Arc::new(Default::default())));
    // The sync queue runs the job here, inside the span Laravel's worker runs each attempt in.
    let id = async { LogsAFailure { project_id: 30 }.dispatch().await }.bind_hub(hub).await?;
    let events = transport.fetch_and_clear_events();
    assert_eq!(events.len(), 1, "{events:?}");
    let event = &events[0];
    assert_eq!(message(event), "`test.logs_a_failure`: the job ran longer than its timeout of 1m");
    assert_eq!(event.tags.get("job").map(String::as_str), Some("test.logs_a_failure"), "{:?}", event.tags);
    assert_eq!(event.tags.get("job_id"), Some(&id.to_string()), "{:?}", event.tags);
    assert_eq!(event.tags.get("job_attempt").map(String::as_str), Some("1"), "{:?}", event.tags);
    assert!(event.contexts.contains_key("Job"), "{:?}", event.contexts);

    // A message that names its job already isn't named twice.
    let mut named = sentry::protocol::Event {
        message: Some("`gallery.thumbs` ran longer than its timeout of 1m".into()),
        ..Default::default()
    };
    let job = app::reporting::Job { name: "gallery.thumbs".into(), id: "01a2455d".into(), attempt: Some(3) };
    job.name_on(&mut named);
    assert_eq!(named.message.as_deref(), Some("`gallery.thumbs` ran longer than its timeout of 1m"));
    assert_eq!(named.tags.get("job_attempt").map(String::as_str), Some("3"));
    Ok(())
}
