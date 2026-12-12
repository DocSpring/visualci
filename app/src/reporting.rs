//! What reaches Sentry: every failure Laravel logs at error level, and for one logged while a queued job runs, the job
//! it came from. Laravel runs each job attempt inside a `job` span that names the job, its id and its attempt, but
//! Sentry's tracing layer only copies a span's fields into an event from a sampled transaction, and the app samples
//! none. So a failure only the job knows about, such as Laravel's "the job ran longer than its timeout of 1m"
//! (VISUALCI-PROD-SERVER-5), arrived without saying which job timed out. [`JobSpans`] keeps those fields on the span,
//! and [`layer`] puts them on the event: the job's name in the message (when it isn't there already) and as the `job`
//! tag, its id as the `job_id` tag and its attempt as `job_attempt`, and all three in a "Job" context.
//!
//! An HTTP request is the same: Laravel runs each request inside a `request` span with its method, path, id and (once
//! routed) its route, and the framework's own failures, such as the limits middleware's "the request took longer than
//! 30s to handle" (VISUALCI-PROD-SERVER-7), are logged inside it but arrived without any of them. [`RequestSpans`]
//! keeps them, and [`layer`] tags the event `http.method` and `http.route` (the route's pattern, like
//! `/api/v1/builds/{build}`, so one route's failures group together whatever the ids) and adds a "Request" context with
//! the method, the path (never the query string) and the request's id. Never headers, tokens, queries or bodies.
//!
//! Two error lines stay in the log only ([`client_gone`]), which rmcp logs when an MCP client has gone away with a
//! response still owed to it: "failed to send pending response during drain" (VISUALCI-PROD-SERVER-P: a
//! `subscriptions/listen` stream whose client closed it, as every listening client does when it exits), and "fail to
//! response message" when its error is "channel closed" (VISUALCI-PROD-SERVER-S: a request's client left before its
//! answer). The response has no one to go to, and nothing on the server failed. So does "response send task failed
//! during drain" when its error is a cancelled task (VISUALCI-PROD-SERVER-T: a rollout's process exiting while rmcp
//! drained a response; listen streams now end at `SIGTERM`, `mcp::listen`). A send task that panicked still reports.

use std::collections::BTreeMap;
use std::fmt;

use sentry::integrations::tracing::ErrorLayer;
use tracing::field::{Field, Visit};
use tracing::{Level, Metadata, Subscriber, span};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;
use tracing_subscriber::registry::LookupSpan;

/// The target of Laravel's spans and lines about queued jobs (`laravel::foundation::telemetry::QUEUE_TARGET`, which
/// `laravel` doesn't re-export).
const QUEUE_TARGET: &str = "laravel::queue";

/// The span Laravel runs each attempt of a queued job in (`Payload::span` in `laravel-rust-queue`).
fn is_job_span(metadata: &Metadata<'_>) -> bool {
    metadata.is_span() && metadata.target() == QUEUE_TARGET && metadata.name() == "job"
}

/// The target of Laravel's request spans and lines (`laravel::foundation::telemetry::REQUEST_TARGET`).
const REQUEST_TARGET: &str = "laravel::request";

/// The span Laravel handles each HTTP request in (`request_span` in `laravel-rust`'s kernel). Its `route` field is
/// recorded once routing has matched one.
fn is_request_span(metadata: &Metadata<'_>) -> bool {
    metadata.is_span() && metadata.target() == REQUEST_TARGET && metadata.name() == "request"
}

/// An HTTP request, as its span names it: only its method, path (the span's path has no query string), id and route.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// The path, without its query string.
    pub path: String,
    /// The request's id (`X-Request-Id`, or one Laravel made up), as its log lines carry it.
    pub id: String,
    /// The matched route's pattern (`/api/v1/builds/{build}`); empty when no route matched.
    pub route: String,
}

impl Visit for Request {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record(field, value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.record(field, format!("{value:?}"));
    }
}

impl Request {
    fn record(&mut self, field: &Field, value: String) {
        match field.name() {
            "method" => self.method = value,
            // The span's path is the URI's path alone; cut a query anyway, should one ever arrive.
            "path" => self.path = value.split('?').next().unwrap_or_default().to_owned(),
            "id" => self.id = value,
            "route" => self.route = value,
            _ => {}
        }
    }

    /// Name the request on a Sentry event: the `http.method` and `http.route` tags and a "Request" context.
    pub fn name_on(&self, event: &mut sentry::protocol::Event<'_>) {
        if !self.method.is_empty() {
            event.tags.insert("http.method".into(), self.method.clone());
        }
        if !self.route.is_empty() {
            event.tags.insert("http.route".into(), self.route.clone());
        }
        let mut context = BTreeMap::new();
        context.insert("method".to_owned(), self.method.clone().into());
        // A matched route names the request without its values (`/api/ui/device/{code}` would put a device code in
        // the path); the raw path only for a request no route matched.
        if self.route.is_empty() {
            context.insert("path".to_owned(), self.path.clone().into());
        } else {
            context.insert("route".to_owned(), self.route.clone().into());
        }
        if !self.id.is_empty() {
            context.insert("id".to_owned(), self.id.clone().into());
        }
        event.contexts.insert("Request".into(), sentry::protocol::Context::Other(context));
    }
}

/// Keeps each request span's [`Request`] in the span's extensions, for [`layer`]'s events.
#[derive(Debug, Default, Clone, Copy)]
pub struct RequestSpans;

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for RequestSpans {
    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        if !is_request_span(attrs.metadata()) {
            return;
        }
        let mut request = Request::default();
        attrs.record(&mut request);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(request);
        }
    }

    fn on_record(&self, id: &span::Id, values: &span::Record<'_>, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id)
            && let Some(request) = span.extensions_mut().get_mut::<Request>()
        {
            values.record(request);
        }
    }
}

/// The HTTP request an event was logged in, if any.
pub fn request_of<S: Subscriber + for<'a> LookupSpan<'a>>(
    event: &tracing::Event<'_>,
    ctx: &Context<'_, S>,
) -> Option<Request> {
    ctx.event_span(event)?.scope().find_map(|span| span.extensions().get::<Request>().cloned())
}

/// A queued job's attempt, as its span names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    /// The job's name (`gallery.thumbs`).
    pub name: String,
    /// The job's id: the `failed_jobs` row and the worker's log lines carry it too.
    pub id: String,
    pub attempt: Option<u64>,
}

impl Visit for Job {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.record(field, value.to_owned());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "attempt" {
            self.attempt = Some(value);
        }
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        if let Ok(value) = u64::try_from(value) {
            self.record_u64(field, value);
        }
    }

    // `%` fields (the job's name and id) arrive here, and print as their `Display`.
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.record(field, format!("{value:?}"));
    }
}

impl Job {
    fn record(&mut self, field: &Field, value: String) {
        match field.name() {
            "job" => self.name = value,
            "id" => self.id = value,
            _ => {}
        }
    }

    /// Name the job on a Sentry event: tags, a context, and its name in the message.
    pub fn name_on(&self, event: &mut sentry::protocol::Event<'_>) {
        if !self.name.is_empty() {
            event.tags.insert("job".into(), self.name.clone());
            if let Some(message) = &mut event.message
                && !message.contains(&self.name)
            {
                *message = format!("`{}`: {message}", self.name);
            }
        }
        if !self.id.is_empty() {
            event.tags.insert("job_id".into(), self.id.clone());
        }
        if let Some(attempt) = self.attempt {
            event.tags.insert("job_attempt".into(), attempt.to_string());
        }
        let mut context = BTreeMap::new();
        context.insert("name".to_owned(), self.name.clone().into());
        context.insert("id".to_owned(), self.id.clone().into());
        if let Some(attempt) = self.attempt {
            context.insert("attempt".to_owned(), attempt.into());
        }
        event.contexts.insert("Job".into(), sentry::protocol::Context::Other(context));
    }
}

/// Keeps each queued job span's [`Job`] in the span's extensions, for [`layer`]'s events.
#[derive(Debug, Default, Clone, Copy)]
pub struct JobSpans;

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for JobSpans {
    fn on_new_span(&self, attrs: &span::Attributes<'_>, id: &span::Id, ctx: Context<'_, S>) {
        if !is_job_span(attrs.metadata()) {
            return;
        }
        let mut job = Job::default();
        attrs.record(&mut job);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(job);
        }
    }

    fn on_record(&self, id: &span::Id, values: &span::Record<'_>, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id)
            && let Some(job) = span.extensions_mut().get_mut::<Job>()
        {
            values.record(job);
        }
    }
}

/// The queued job an event was logged in, if any.
pub fn job_of<S: Subscriber + for<'a> LookupSpan<'a>>(event: &tracing::Event<'_>, ctx: &Context<'_, S>) -> Option<Job> {
    ctx.event_span(event)?.scope().find_map(|span| span.extensions().get::<Job>().cloned())
}

/// Sentry's [`ErrorLayer`], with each event named after the queued job or HTTP request it was logged in. The layer
/// takes no event mapper, so this puts an event processor on a scope pushed around the capture: the event is built
/// and sent inside [`ErrorLayer`]'s `on_event`, on this thread's hub, which runs the processor on it.
struct Named(ErrorLayer);

/// rmcp's line for a response it couldn't send because the client's connection had closed: the client left.
const CLIENT_GONE: &str = "failed to send pending response during drain";

/// rmcp's line when sending a request's response fails; only its [`CHANNEL_CLOSED`] error means the client left.
const NOT_SENT: &str = "fail to response message";

/// The error of a response sent to a client that has gone.
const CHANNEL_CLOSED: &str = "channel closed";

/// rmcp's line when a response's send task ended without finishing; only a [`cancelled`] task is the process exiting.
const SEND_TASK_FAILED: &str = "response send task failed during drain";

/// Whether an error is tokio's `JoinError` for a cancelled task ("task 28059 was cancelled"), not one that panicked.
fn cancelled(error: &str) -> bool {
    error.strip_prefix("task ").and_then(|rest| rest.strip_suffix(" was cancelled")).is_some_and(|id| !id.contains(' '))
}

/// Whether an error line is rmcp's [`CLIENT_GONE`], its [`NOT_SENT`] with the error [`CHANNEL_CLOSED`], or its
/// [`SEND_TASK_FAILED`] for a [`cancelled`] task: none is a failure of ours. Any other error sending a response still
/// reports.
fn client_gone(event: &tracing::Event<'_>) -> bool {
    #[derive(Default)]
    struct Fields {
        message: Option<String>,
        error: Option<String>,
    }
    impl Visit for Fields {
        fn record_str(&mut self, field: &Field, value: &str) {
            match field.name() {
                "message" => self.message = Some(value.to_string()),
                "error" => self.error = Some(value.to_string()),
                _ => {}
            }
        }
        fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
            match field.name() {
                "message" => self.message = Some(format!("{value:?}")),
                "error" => self.error = Some(format!("{value:?}")),
                _ => {}
            }
        }
    }
    if !event.metadata().target().starts_with("rmcp::") {
        return false;
    }
    let mut fields = Fields::default();
    event.record(&mut fields);
    match fields.message.as_deref() {
        Some(CLIENT_GONE) => true,
        Some(NOT_SENT) => fields.error.as_deref() == Some(CHANNEL_CLOSED),
        Some(SEND_TASK_FAILED) => fields.error.as_deref().is_some_and(cancelled),
        _ => false,
    }
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Named {
    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        if *event.metadata().level() != Level::ERROR || client_gone(event) {
            return;
        }
        let job = job_of(event, &ctx);
        let request = request_of(event, &ctx);
        if job.is_none() && request.is_none() {
            return self.0.on_event(event, ctx);
        }
        sentry::with_scope(
            |scope| {
                scope.add_event_processor(move |mut report| {
                    if let Some(job) = &job {
                        job.name_on(&mut report);
                    }
                    if let Some(request) = &request {
                        request.name_on(&mut report);
                    }
                    Some(report)
                })
            },
            || self.0.on_event(event, ctx),
        );
    }
}

/// The layer that sends to Sentry every line logged at error level, each naming the queued job or the HTTP request it
/// came from. It sees error lines and the job and request spans only (its filter), and starts no Sentry spans: the app
/// samples no traces, and [`ErrorLayer`] sends none.
pub fn layer<S>() -> impl Layer<S> + Send + Sync + 'static
where
    S: Subscriber + for<'a> LookupSpan<'a> + Send + Sync,
{
    Named(ErrorLayer::new()).and_then(JobSpans).and_then(RequestSpans).with_filter(
        tracing_subscriber::filter::filter_fn(|metadata| {
            *metadata.level() == Level::ERROR || is_job_span(metadata) || is_request_span(metadata)
        }),
    )
}

/// Run `work` (a blocking task's, on its own thread) on a hub of its own, forked from `parent` (the caller's, taken
/// before it moved threads), with `tags` on its scope: a panic in it, or an error it logs, names what it was working
/// on. VISUALCI-PROD-SERVER-M was a diff that panicked six times without saying which build or images; a panic
/// reaches Sentry through its panic hook, which no span's fields reach. The tags stay on this hub, never on another
/// thread's events.
pub fn tagged<T>(parent: &std::sync::Arc<sentry::Hub>, tags: &[(&str, String)], work: impl FnOnce() -> T) -> T {
    let hub = std::sync::Arc::new(sentry::Hub::new_from_top(parent));
    sentry::Hub::run(hub, || {
        sentry::configure_scope(|scope| {
            for (key, value) in tags {
                scope.set_tag(key, value);
            }
        });
        work()
    })
}
