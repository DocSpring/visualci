//! What reaches Sentry: every failure Laravel logs at error level, and for one logged while a queued job runs, the job
//! it came from. Laravel runs each job attempt inside a `job` span that names the job, its id and its attempt, but
//! Sentry's tracing layer only copies a span's fields into an event from a sampled transaction, and the app samples
//! none. So a failure only the job knows about, such as Laravel's "the job ran longer than its timeout of 1m"
//! (VISUALCI-PROD-SERVER-5), arrived without saying which job timed out. [`JobSpans`] keeps those fields on the span,
//! and [`layer`] puts them on the event: the job's name in the message (when it isn't there already) and as the `job`
//! tag, its id as the `job_id` tag and its attempt as `job_attempt`, and all three in a "Job" context.

use std::collections::BTreeMap;
use std::fmt;

use sentry::integrations::tracing::EventMapping;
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

/// The layer that sends to Sentry every line logged at error level, each naming the queued job it came from. It sees
/// error lines and the job spans only (its filter), and starts no Sentry spans: the app samples no traces.
pub fn layer<S>() -> impl Layer<S> + Send + Sync + 'static
where
    S: Subscriber + for<'a> LookupSpan<'a> + Send + Sync,
{
    let sentry = sentry::integrations::tracing::layer().span_filter(|_| false).event_mapper(|event, ctx| {
        if *event.metadata().level() != Level::ERROR {
            return EventMapping::Ignore;
        }
        let mut report = sentry::integrations::tracing::event_from_event(event, None::<&Context<'_, S>>);
        if let Some(job) = job_of(event, &ctx) {
            job.name_on(&mut report);
        }
        EventMapping::Event(Box::new(report))
    });
    sentry.and_then(JobSpans).with_filter(tracing_subscriber::filter::filter_fn(|metadata| {
        *metadata.level() == Level::ERROR || is_job_span(metadata)
    }))
}
