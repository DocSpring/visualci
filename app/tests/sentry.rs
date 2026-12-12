//! Errors reach Sentry: every failure Laravel logs at error level goes through Sentry's tracing layer (lib.rs), so a
//! production 500 shows up there and not only in the pod's log, and one logged in a queued job names the job
//! (reporting.rs), and one logged while handling an HTTP request names its method and route (reporting.rs). Its own
//! test binary: Sentry's hub and the tracing subscriber are per process.

use std::sync::{Arc, Once};

use laravel::http::middleware::Timeout;
use laravel::queue::{Queueable, job};
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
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
    assert!(!events[0].tags.contains_key("http.route"), "no request: {:?}", events[0].tags);
    Ok(())
}

/// VISUALCI-PROD-SERVER-P: rmcp logs an error when an MCP client has gone away with a response still owed to it (a
/// listening client that exited). Nothing failed on the server, so it stays in the log; rmcp's other errors, and the
/// same words from anywhere else, still reach Sentry.
#[laravel::test(app = app::testing::create_without_test_logs)]
async fn an_mcp_client_leaving_mid_response_isnt_reported(app: Application) -> laravel::Result<()> {
    install_logging(&app);
    let events = sentry::test::with_captured_events(|| {
        tracing::error!(target: "rmcp::service", error = "channel closed", "failed to send pending response during drain");
        tracing::error!(target: "rmcp::service", error = "boom", "response send task failed during drain");
        tracing::error!("failed to send pending response during drain");
    });
    let messages: Vec<String> = events.iter().map(message).collect();
    assert_eq!(
        messages,
        ["response send task failed during drain", "failed to send pending response during drain"],
        "{events:?}"
    );
    Ok(())
}

/// VISUALCI-PROD-SERVER-T: rmcp logs "response send task failed during drain" when a response's send task ends
/// without finishing (rmcp 3.12's service.rs:1851, `tracing::error!(%error, ...)`, with tokio's `JoinError`). A task
/// cancelled as the process exits stays in the log; one that panicked still reaches Sentry.
#[laravel::test(app = app::testing::create_without_test_logs)]
async fn a_response_send_task_cancelled_at_exit_isnt_reported(app: Application) -> laravel::Result<()> {
    let cancelled = tokio::spawn(std::future::pending::<()>());
    cancelled.abort();
    let cancelled = cancelled.await.expect_err("an aborted task");
    assert!(cancelled.is_cancelled(), "{cancelled}");
    let panicked = tokio::spawn(async { panic!("boom") }).await.expect_err("a panicked task");
    assert!(panicked.is_panic(), "{panicked}");
    install_logging(&app);
    let events = sentry::test::with_captured_events(|| {
        let error = cancelled;
        tracing::error!(target: "rmcp::service", %error, "response send task failed during drain");
        let error = panicked;
        tracing::error!(target: "rmcp::service", %error, "response send task failed during drain");
        tracing::error!(target: "rmcp::service", error = "task 7 was cancelled by someone", "response send task failed during drain");
    });
    let errors: Vec<String> = events.iter().map(|e| format!("{:?}", e.contexts.get("Rust Tracing Fields"))).collect();
    assert_eq!(events.len(), 2, "only the panic and the unknown error: {errors:?}");
    assert!(errors[0].contains("panicked"), "{errors:?}");
    Ok(())
}

/// VISUALCI-PROD-SERVER-S: rmcp logs "fail to response message" when a request's response can't be sent. With the
/// error "channel closed" its client left before the answer, which stays in the log; any other error sending it, and
/// the same words from anywhere else, still reach Sentry. Each line is rmcp 3.12's own call (service.rs:1581,
/// `tracing::error!(%error, "fail to response message")`), with its target, and tokio's closed-channel error, whose
/// Display is "channel closed".
#[laravel::test(app = app::testing::create_without_test_logs)]
async fn a_response_to_an_mcp_client_that_left_isnt_reported(app: Application) -> laravel::Result<()> {
    install_logging(&app);
    let events = sentry::test::with_captured_events(|| {
        let error = tokio::sync::mpsc::error::SendError(());
        tracing::error!(target: "rmcp::service", %error, "fail to response message");
        let error = std::io::Error::other("connection reset");
        tracing::error!(target: "rmcp::service", %error, "fail to response message");
        tracing::error!(target: "rmcp::service", "fail to response message");
        let error = tokio::sync::mpsc::error::SendError(());
        tracing::error!(%error, "fail to response message");
    });
    assert_eq!(events.len(), 3, "{events:?}");
    assert!(events.iter().all(|e| message(e) == "fail to response message"), "{events:?}");
    Ok(())
}

/// A hub that keeps the events it would send, for a test that awaits (`with_captured_events` takes a closure).
fn capturing_hub() -> (Arc<sentry::Hub>, Arc<sentry::test::TestTransport>) {
    let transport = sentry::test::TestTransport::new();
    let mut options = sentry::ClientOptions::new();
    options.dsn = Some("https://public@sentry.invalid/1".parse().expect("a DSN"));
    options.transport = Some(Arc::new(transport.clone()));
    let hub = Arc::new(sentry::Hub::new(Some(Arc::new(options.into())), Arc::new(Default::default())));
    (hub, transport)
}

/// A route slower than its timeout, as the request in VISUALCI-PROD-SERVER-7 was (an MCP call that waited longer
/// than the framework's 30 seconds).
async fn slow(Params(_id): Params<i64>) -> &'static str {
    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
    "too late"
}

fn app_with_a_slow_route() -> Application {
    app::testing::configure_without_test_logs()
        .with_routing(|routing, _| {
            routing.routes(|route| {
                route.get("/test/slow/{id}", slow).middleware(Timeout::after(200.milliseconds()));
            });
        })
        .create()
}

/// VISUALCI-PROD-SERVER-7: the limits middleware's "the request took longer than 30s to handle" said nothing of the
/// request. The timeout's report carries the method and the route's pattern as tags and in a Request context, without
/// the path's values (a matched route needs no raw path) or its query string.
#[laravel::test(app = app_with_a_slow_route)]
async fn a_request_that_times_out_names_its_route(app: Application) -> laravel::Result<()> {
    install_logging(&app);
    let (hub, transport) = capturing_hub();
    let response = async { app.get("/test/slow/42?token=secret-value").await }.bind_hub(hub).await;
    response.assert_status(503);
    let events = transport.fetch_and_clear_events();
    let event = events
        .iter()
        .find(|e| message(e).contains("took longer than"))
        .unwrap_or_else(|| panic!("the timeout is reported: {events:?}"));
    assert_eq!(event.tags.get("http.method").map(String::as_str), Some("GET"), "{:?}", event.tags);
    assert_eq!(event.tags.get("http.route").map(String::as_str), Some("/test/slow/{id}"), "{:?}", event.tags);
    let Some(sentry::protocol::Context::Other(request)) = event.contexts.get("Request") else {
        panic!("a Request context: {:?}", event.contexts);
    };
    assert_eq!(request.get("method"), Some(&"GET".into()));
    assert_eq!(request.get("path"), None, "the route names it; no raw path: {request:?}");
    assert_eq!(request.get("route"), Some(&"/test/slow/{id}".into()));
    assert!(request.get("id").is_some_and(|id| id.as_str().is_some_and(|id| !id.is_empty())), "{request:?}");
    assert!(!format!("{event:?}").contains("secret-value"), "no query string: {event:?}");
    assert!(!format!("{:?}", event.contexts).contains("/test/slow/42"), "no raw path: {:?}", event.contexts);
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
    let (hub, transport) = capturing_hub();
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

/// VISUALCI-PROD-SERVER-M: a diff panicked six times without naming its build or images. Work a blocking thread runs
/// in `reporting::tagged` carries its tags on what it reports (the panic hook captures on the active hub, as
/// `capture_message` does here), and they stay off what's reported after it, and on other threads.
#[laravel::test(app = app::testing::create_without_test_logs)]
async fn a_blocking_diff_s_reports_name_its_build_and_images(app: Application) -> laravel::Result<()> {
    install_logging(&app);
    let (hub, transport) = capturing_hub();
    async {
        let parent = sentry::Hub::current();
        let tags = vec![("diff.build_id", "13004".to_owned()), ("diff.head_image", "abc".to_owned())];
        tokio::task::spawn_blocking(move || {
            app::reporting::tagged(&parent, &tags, || {
                sentry::capture_message("the diff panicked", sentry::Level::Fatal);
                tracing::error!("the diff failed");
            });
        })
        .await
        .expect("the blocking task ends");
        sentry::capture_message("after the diff", sentry::Level::Error);
    }
    .bind_hub(hub)
    .await;
    let events = transport.fetch_and_clear_events();
    assert_eq!(events.len(), 3, "{events:?}");
    for event in &events[..2] {
        assert_eq!(event.tags.get("diff.build_id").map(String::as_str), Some("13004"), "{:?}", event.tags);
        assert_eq!(event.tags.get("diff.head_image").map(String::as_str), Some("abc"), "{:?}", event.tags);
    }
    assert!(!events[2].tags.keys().any(|k| k.starts_with("diff.")), "the tags stay inside: {:?}", events[2].tags);
    Ok(())
}
