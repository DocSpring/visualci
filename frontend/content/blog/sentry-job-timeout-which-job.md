---
title: Your Sentry error says the job timed out, but not which job
description: A background job in our Rust server timed out in production, and Sentry got one line and a source location. The job's name and ID were on a tracing span, and Sentry's tracing layer dropped them because we don't sample traces. How we found the job without Sentry, why the fields vanished, and the fix for both the report and the job.
date: 2026-12-07T17:00:00+13:00
author: Nathan Broadbent
draft: false
---

On 5 December this reached Sentry from one of VisualCI's queue workers:

```
the job ran longer than its timeout of 1m
```

That was all. The event had the message and a source location in the framework's worker code. It had no job name, no job ID, no breadcrumbs, and an empty trace. VisualCI's server is a [Laravel Rust](/blog/laravel-rust-rewrite/) app, and its workers run many kinds of job. Sentry couldn't tell us which one had run too long.

## Finding the job without Sentry

Two other places knew.

The worker's log had the line `gallery.thumbs failed 1m` at the same second as the Sentry event. The failed-jobs table had the job itself: its ID, and a payload naming `gallery.thumbs` and a project. That's the job that makes thumbnails for a project's screenshot gallery, and the project was VisualCI's own.

The table also had when the job was dispatched, and that was 13 minutes before it failed. It looked like the queue had been backed up for 13 minutes. It hadn't. Those 13 minutes are the job's retry schedule:

| | Time |
|---|---|
| First attempt | 1 minute, timed out |
| Backoff | 1 minute |
| Second attempt | 1 minute, timed out |
| Backoff | 10 minutes |
| Third attempt | 1 minute, timed out, failed for good |

A retried attempt only logs a warning, and warnings don't go to Sentry, so Sentry saw only the third attempt. If you read a job's dispatch time against its failure, subtract the backoff before you blame the queue.

## Why the job's name never reached Sentry

The framework knows which job it's running. It runs each attempt inside a tracing span called `job`, with the job's name, ID and attempt number as fields. An error logged during the job happens inside that span. So why didn't the event have them?

Two reasons, and either was enough.

**Our Sentry layer never saw the span.** We'd filtered the layer to error-level events, so it wouldn't send every info line to Sentry. The `job` span is at info level, so the filter hid it.

**Sentry's tracing layer only keeps span fields on a sampled transaction.** In sentry-tracing, an event picks up its parent spans' fields from the Sentry span or transaction each tracing span started. A span with no parent starts a new transaction, and the `job` span has no parent. We sample no traces, and an unsampled transaction throws away the data you set on it: `Transaction::set_data` does nothing when there's no sampled transaction behind it. So even with the filter fixed, the job's fields would have reached a transaction that didn't keep them.

This is easy to miss, because the fields are right there in your logs. The log formatter prints the span's fields with every line. Sentry gets them only if traces are sampled.

## Putting the job on every error

We didn't want to sample traces just to name a job. The fix ([#288](https://github.com/DocSpring/visualci/pull/288)) is a small layer of our own beside Sentry's.

- **Keep the job on the span.** A layer watches for the framework's `job` spans and stores the name, ID and attempt in the span's extensions, where any later event inside the span can find them.
- **Put it on the event.** The Sentry layer still sends only error-level events and starts no Sentry spans. Its event mapper walks up from the event to the nearest job span and adds three tags (`job`, `job_id`, `job_attempt`) and a "Job" context.
- **Name the job in the message:** "`gallery.thumbs`: the job ran longer than its timeout of 1m". The name goes in the message, but the ID doesn't: Sentry groups events like these, which have no stack trace, by their message, and an ID in it would make every run its own issue.

```rust
let sentry = sentry::integrations::tracing::layer()
    .span_filter(|_| false)
    .event_mapper(|event, ctx| {
        if *event.metadata().level() != Level::ERROR {
            return EventMapping::Ignore;
        }
        let mut report =
            sentry::integrations::tracing::event_from_event(event, None::<&Context<'_, S>>);
        if let Some(job) = job_of(event, &ctx) {
            job.name_on(&mut report);
        }
        EventMapping::Event(Box::new(report))
    });
sentry.and_then(JobSpans).with_filter(filter_fn(|metadata| {
    *metadata.level() == Level::ERROR || is_job_span(metadata)
}))
```

The filter now lets through error events and the job spans, nothing else. This covers every error logged during a job, not just timeouts. A test runs a real job that logs an error and checks the event has the job's name in its message and all three tags, and it fails with the old layer.

We've also proposed a fix upstream ([laravel/rust-framework#915](https://github.com/laravel/rust-framework/pull/915)) that puts the job's name in the timeout error itself. When it ships, our layer sees the name already in the message and doesn't add it twice.

## Why the job took more than a minute

The job was doing what it was written to do, just too much of it at once. It made every missing thumbnail in one run, one after another. Each one was an S3 download with a checksum, a PNG decode, a resize, a WebP encode, an S3 upload and two database rows. That morning VisualCI's own gallery needed 48 new thumbnails at once, from screenshots up to 6,006 pixels tall. That took more than a minute, three times.

Raising the timeout would have worked until a bigger gallery came along. Instead the job now works to a budget:

- It makes up to 4 thumbnails at a time.
- It starts new ones only until 40 seconds have passed, and always starts at least one, so every run makes progress.
- If thumbnails are left, it queues itself again. A run in which every thumbnail failed doesn't requeue, so a failure that keeps happening can't loop forever: it fails and retries as before.
- Its timeout is 3 minutes, leaving room past the budget for the thumbnails still in flight.

Nothing was lost in the meantime. The job writes each thumbnail's row as soon as it's made and skips any that already have one, so each timed-out attempt kept its work, and a later sync finished the gallery.

## What to take from it

- **If you use sentry-tracing without sampling traces, span fields don't reach your events.** Copy the fields you need onto the event yourself, as tags or context, in an event mapper.
- **Check what your layer's filter hides.** A level filter that keeps info lines out of Sentry also keeps out the info-level spans that carry your context.
- **Put names in messages, and IDs in tags.** Names make an issue readable, and IDs in the message break grouping.
- **Subtract the retry backoff before you blame the queue.** A job that failed 13 minutes after dispatch can have spent 11 of them waiting to retry.
- **Give batch jobs a time budget and let them requeue.** A bigger timeout only moves the point where the batch is too big.
