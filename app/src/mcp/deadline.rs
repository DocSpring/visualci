//! How long an MCP tool call may run and how many run at once: each call gets [`TOOL_DEADLINE`] from its request's
//! start and one of this process's slots, and past the deadline it's answered with a tool error and stopped or
//! finished in the background ([`PastDeadline`]).

use rmcp::ErrorData;

use super::counters::{self, record_tool_timeout};
use super::{internal, tool_error};

/// How long one tool call may take. `/mcp` keeps the framework's 30-second limit on every request (an unbounded route
/// on a public endpoint would let stuck calls pile up and hold the web workers), so a call is stopped a little before
/// it and answered with a tool error that says so: the request ends with an answer, never a cut connection and a
/// reported "the request took longer than 30s to handle" (VISUALCI-PROD-SERVER-7, a download_build that waited 50
/// seconds). Every tool that waits for something waits for less than this ([`MAX_WAIT`]).
pub const TOOL_DEADLINE: std::time::Duration = std::time::Duration::from_secs(25);

/// The longest any tool waits for work in the background (an archive, a build still comparing), inside
/// [`TOOL_DEADLINE`] with room for the work around the wait.
pub const MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// When an MCP request reached [`handle`](super::handle) (or the admin endpoint's), before rmcp read its body: the
/// tool deadline counts from here, so a large upload's transfer time comes out of it rather than pushing the request
/// past the 30 second limit.
#[derive(Clone, Copy, Debug)]
pub struct Started(pub std::time::Instant);

/// When the MCP request a call came in on started ([`Started`]); now, if it wasn't recorded.
#[must_use]
pub fn started(rc: &rmcp::service::RequestContext<rmcp::RoleServer>) -> std::time::Instant {
    rc.extensions
        .get::<axum::http::request::Parts>()
        .and_then(|p| p.extensions.get::<Started>())
        .map_or_else(std::time::Instant::now, |s| s.0)
}

/// What happens to a call still running at its deadline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PastDeadline {
    /// Stopped: a call that only reads (get_build, get_snapshot, contact_sheet) has nothing to finish, and left running
    /// it would keep its memory and its slot for nobody (5 Dec 2026: retried calls stacked up on web pods).
    Stop,
    /// Carried on to the end in the background, so nothing is left half done (a build marked processing with no job, a
    /// review approved with its GitHub check not yet updated). It keeps its slot until it ends.
    Finish,
}

impl PastDeadline {
    /// For a tool by its annotations: a read-only tool is stopped, any other finishes. download_build is read-only for
    /// its caller but writes a download row and then queues its job, so it finishes.
    pub(crate) fn of(tool: Option<&rmcp::model::Tool>) -> Self {
        match tool {
            Some(t)
                if t.name != "download_build"
                    && t.annotations.as_ref().and_then(|a| a.read_only_hint) == Some(true) =>
            {
                Self::Stop
            }
            _ => Self::Finish,
        }
    }
}

/// How many MCP tool calls one web process runs at once (`VISUALCI_MCP_CONCURRENCY`, 8 by default). A call that finds
/// none free within [`SLOT_WAIT`] is answered "busy" without starting. One heavy call can take a few hundred MB, so
/// this, times the heaviest call, is what bounds a pod's memory: on 5 Dec 2026 a client retrying a call reconnected to
/// each pod straight after it restarted, and both web pods were OOM-killed together, again and again.
fn tool_slots() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOTS: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> = std::sync::LazyLock::new(|| {
        let n = std::env::var("VISUALCI_MCP_CONCURRENCY").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0);
        std::sync::Arc::new(tokio::sync::Semaphore::new(n.unwrap_or(8)))
    });
    &SLOTS
}

/// The admin endpoint's own slots: two, apart from [`tool_slots`], so staff can still use the ops tools when ordinary
/// calls have taken every slot, which is when they're needed.
fn admin_slots() -> &'static std::sync::Arc<tokio::sync::Semaphore> {
    static SLOTS: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
        std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(2)));
    &SLOTS
}

/// Which slots a call takes: an ordinary tool's, or the admin endpoint's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slots {
    Tools,
    Admin,
}

/// How long a busy answer asks the client to wait before calling again: long enough for most calls to end, so a
/// retrying agent backs off instead of adding to the queue.
pub const BUSY_RETRY_SECS: u64 = 15;

/// How long a call waits for a free slot before it's answered "busy".
pub const SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// Answer a tool call within [`TOOL_DEADLINE`] of its request's start, in one of this process's slots
/// ([`tool_slots`]). The call runs on a task of its own. Past the deadline the client gets a tool error saying so, and
/// the call is stopped or finishes in the background, as `past` says. Callers run `call` inside the request's Laravel
/// context.
pub(crate) async fn within_deadline(
    name: &str,
    started: std::time::Instant,
    slots: Slots,
    past: PastDeadline,
    call: impl std::future::Future<Output = Result<rmcp::model::CallToolResponse, ErrorData>> + Send + 'static,
) -> Result<rmcp::model::CallToolResponse, ErrorData> {
    let limit = (started + TOOL_DEADLINE).saturating_duration_since(std::time::Instant::now());
    let pool = match slots {
        Slots::Tools => tool_slots(),
        Slots::Admin => admin_slots(),
    };
    within(pool, limit, name, past, call).await
}

async fn within(
    slots: &std::sync::Arc<tokio::sync::Semaphore>,
    limit: std::time::Duration,
    name: &str,
    past: PastDeadline,
    call: impl std::future::Future<Output = Result<rmcp::model::CallToolResponse, ErrorData>> + Send + 'static,
) -> Result<rmcp::model::CallToolResponse, ErrorData> {
    use tracing::Instrument as _;
    let Ok(Ok(slot)) = tokio::time::timeout(SLOT_WAIT.min(limit), slots.clone().acquire_owned()).await else {
        tracing::warn!(tool = name, "an MCP tool call found no free slot; answered busy");
        counters::record_tool_busy(name);
        return Ok(rmcp::model::CallToolResponse::Complete(tool_error(format!(
            "VisualCI is busy with other MCP calls on this server, so {name} didn't start and nothing was done. Wait \
             {BUSY_RETRY_SECS} seconds before calling it again, and ask for less at once if you can."
        ))));
    };
    // In the request's span, so what the tool logs carries the request's tags (Laravel's context doesn't bring it).
    // A call that finishes after its answer was sent logs its error itself: nobody else sees it. The slot is freed
    // when the call ends or is stopped, not when the answer is sent.
    let tool = name.to_owned();
    let call = crate::held_slot::scope(slot, async move {
        let result = call.await;
        if let Err(e) = &result {
            tracing::warn!(tool, error = %e.message, "an MCP tool call failed");
        }
        result
    })
    .instrument(tracing::Span::current());
    let mut task = tokio::spawn(call);
    match tokio::time::timeout(limit, &mut task).await {
        Ok(Ok(result)) => return result,
        // A panic is reported by Sentry's panic integration; the caller gets no details of it.
        Ok(Err(_)) => return Err(internal(format!("the {name} call stopped unexpectedly"))),
        Err(_) => {}
    }
    // Not an error report: the caller has its answer, and the line says which tool was slow. The counter is what's
    // alerted on, when it happens often.
    record_tool_timeout(name);
    let secs = TOOL_DEADLINE.as_secs();
    let message = match past {
        PastDeadline::Stop => {
            task.abort();
            tracing::warn!(tool = name, "an MCP tool call ran out of time; stopped");
            format!(
                "{name} didn't finish within {secs} seconds, so it was stopped and this answer comes without its \
                 result. Ask for less at once (fewer pages, a smaller limit, a glob), or try again later."
            )
        }
        PastDeadline::Finish => {
            // Dropping the handle detaches the task; it doesn't cancel it.
            tracing::warn!(tool = name, "an MCP tool call ran out of time; it carries on in the background");
            format!(
                "{name} didn't finish within {secs} seconds, so this answer comes without its result. The call \
                 carries on in the background and finishes what it started: check what it did (get_build, \
                 list_builds) before calling it again, or ask for less at once."
            )
        }
    };
    Ok(rmcp::model::CallToolResponse::Complete(tool_error(message)))
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;

    fn run<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime").block_on(future)
    }

    /// A tool call that runs out of time answers with a tool error that names it, not a cut connection, and carries on
    /// to the end in the background instead of stopping halfway.
    #[test]
    fn a_tool_call_past_its_deadline_answers_with_a_tool_error_and_finishes() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static FINISHED: AtomicBool = AtomicBool::new(false);
        let slow = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            FINISHED.store(true, Ordering::SeqCst);
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "late": true }))))
        };
        let answer = run(async {
            let answer =
                within(&slots(4), std::time::Duration::from_millis(20), "download_build", PastDeadline::Finish, slow)
                    .await;
            assert!(!FINISHED.load(Ordering::SeqCst), "answered before the call finished");
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            answer
        })
        .expect("an answer");
        assert!(FINISHED.load(Ordering::SeqCst), "the call carried on past its deadline");
        let rmcp::model::CallToolResponse::Complete(result) = answer else { panic!("a complete answer") };
        assert_eq!(result.is_error, Some(true));
        let text = result.content[0].as_text().map(|t| t.text.clone()).unwrap_or_default();
        assert!(text.starts_with("download_build didn't finish within 25 seconds"), "{text}");
        assert!(text.contains("carries on in the background"), "{text}");
        let counted = |tool: &str| tool_timeouts().into_iter().find(|(t, _)| t == tool).map_or(0, |(_, n)| n);
        assert_eq!(counted("download_build"), 1, "counted for the metrics");

        let quick = async { Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "ok": true })))) };
        let answer = run(within(&slots(4), std::time::Duration::from_secs(1), "get_build", PastDeadline::Stop, quick))
            .expect("an answer");
        let rmcp::model::CallToolResponse::Complete(result) = answer else { panic!("a complete answer") };
        assert_ne!(result.is_error, Some(true));
        assert_eq!(counted("get_build"), 0, "a call in time isn't counted");
    }

    fn slots(n: usize) -> std::sync::Arc<tokio::sync::Semaphore> {
        std::sync::Arc::new(tokio::sync::Semaphore::new(n))
    }

    fn text(answer: Result<rmcp::model::CallToolResponse, ErrorData>) -> (Option<bool>, String) {
        let rmcp::model::CallToolResponse::Complete(result) = answer.expect("an answer") else {
            panic!("a complete answer")
        };
        (result.is_error, result.content.first().and_then(|c| c.as_text()).map(|t| t.text.clone()).unwrap_or_default())
    }

    /// A read-only call past its deadline is stopped, not left running: it frees its memory and its slot.
    #[test]
    fn a_read_only_call_past_its_deadline_is_stopped() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static FINISHED: AtomicBool = AtomicBool::new(false);
        let pool = slots(1);
        let slow = async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            FINISHED.store(true, Ordering::SeqCst);
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "late": true }))))
        };
        let (error, message) = text(run(async {
            let answer =
                within(&pool, std::time::Duration::from_millis(20), "get_snapshot", PastDeadline::Stop, slow).await;
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            answer
        }));
        assert!(!FINISHED.load(Ordering::SeqCst), "the call was stopped");
        assert_eq!(error, Some(true));
        assert!(message.contains("so it was stopped"), "{message}");
        assert_eq!(pool.available_permits(), 1, "its slot is free again");
    }

    /// A stopped call's work on a blocking thread keeps the call's slot until it ends: stopping the task can't stop it.
    #[test]
    fn a_stopped_calls_blocking_work_keeps_its_slot_until_it_ends() {
        let pool = slots(1);
        let rt = tokio::runtime::Builder::new_multi_thread().enable_time().build().expect("a runtime");
        let (error, _) = text(rt.block_on(async {
            let call = async {
                let held = crate::held_slot::for_blocking();
                assert!(held.is_some(), "a tool call has a slot to hand on");
                tokio::task::spawn_blocking(move || {
                    let _held = held;
                    std::thread::sleep(std::time::Duration::from_millis(600));
                })
                .await
                .ok();
                Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "late": true }))))
            };
            within(&pool, std::time::Duration::from_millis(50), "get_snapshot", PastDeadline::Stop, call).await
        }));
        assert_eq!(error, Some(true), "stopped at its deadline");
        assert_eq!(pool.available_permits(), 0, "the blocking work still holds the slot");
        std::thread::sleep(std::time::Duration::from_millis(900));
        assert_eq!(pool.available_permits(), 1, "freed when the blocking work ended");
        assert!(crate::held_slot::for_blocking().is_none(), "no slot outside a tool call");
        rt.shutdown_background();
    }

    /// Read-only tools are stopped at the deadline; tools that write, unknown tools and download_build (which writes a
    /// row and queues a job) finish.
    #[test]
    fn which_calls_are_stopped_follows_the_tools_annotations() {
        let router = VisualCi::new().tool_router;
        let past = |name: &str| PastDeadline::of(router.get(name));
        for name in ["get_build", "get_snapshot", "contact_sheet", "list_builds", "whoami"] {
            assert_eq!(past(name), PastDeadline::Stop, "{name}");
        }
        for name in ["review", "upload_snapshots", "finalize_build", "download_build", "no_such_tool"] {
            assert_eq!(past(name), PastDeadline::Finish, "{name}");
        }
    }

    /// No more calls run at once than there are slots, however many arrive together: the rest wait for a slot, and a
    /// call that finds none within SLOT_WAIT is answered busy, without starting.
    #[test]
    fn calls_beyond_the_slots_wait_and_then_are_answered_busy() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        static STARTED: AtomicUsize = AtomicUsize::new(0);
        let pool = slots(2);
        let call = |hold: u64| async move {
            STARTED.fetch_add(1, Ordering::SeqCst);
            let now = RUNNING.fetch_add(1, Ordering::SeqCst) + 1;
            MOST.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(std::time::Duration::from_millis(hold)).await;
            RUNNING.fetch_sub(1, Ordering::SeqCst);
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "ok": true }))))
        };
        let answers =
            tokio::runtime::Builder::new_multi_thread().enable_time().build().expect("a runtime").block_on(async {
                // Six short calls: two run at once, the others wait their turn and all finish.
                let short: Vec<_> = (0..6)
                    .map(|_| {
                        let pool = pool.clone();
                        tokio::spawn(async move {
                            within(&pool, std::time::Duration::from_secs(5), "get_build", PastDeadline::Stop, call(50))
                                .await
                        })
                    })
                    .collect();
                let mut answers = Vec::new();
                for t in short {
                    answers.push(t.await.expect("joined"));
                }
                answers
            });
        assert_eq!(MOST.load(Ordering::SeqCst), 2, "never more than two at once");
        assert!(answers.into_iter().all(|a| text(a).0 != Some(true)), "every call that got a slot answered");

        // A write call past its deadline carries on detached and keeps its slot until it really ends: with 8 slots, it
        // and 7 slow calls fill them, and a ninth call is answered busy, never starts, and is told how long to wait.
        STARTED.store(0, Ordering::SeqCst);
        let pool = slots(8);
        let rt = tokio::runtime::Builder::new_multi_thread().enable_time().build().expect("a runtime");
        let (error, message) = text(rt.block_on(async {
            let (late_error, late) = text(
                within(&pool, std::time::Duration::from_millis(10), "review", PastDeadline::Finish, call(6_000)).await,
            );
            assert_eq!(late_error, Some(true));
            assert!(late.contains("carries on in the background"), "{late}");
            assert_eq!(pool.available_permits(), 7, "the detached write still holds its slot");
            for _ in 0..7 {
                let pool = pool.clone();
                tokio::spawn(async move {
                    within(&pool, std::time::Duration::from_secs(10), "get_build", PastDeadline::Stop, call(6_000))
                        .await
                });
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            within(&pool, std::time::Duration::from_secs(10), "get_build", PastDeadline::Stop, call(0)).await
        }));
        assert_eq!(error, Some(true));
        assert!(message.starts_with("VisualCI is busy with other MCP calls"), "{message}");
        assert!(message.contains(&format!("Wait {BUSY_RETRY_SECS} seconds")), "{message}");
        assert_eq!(STARTED.load(Ordering::SeqCst), 8, "the ninth call never started");
        assert!(tool_busy().iter().any(|(t, n)| t == "get_build" && *n >= 1), "counted for the metrics");
        rt.shutdown_background();
    }

    /// The call runs in the caller's span, so what a tool logs carries the request's tags.
    #[test]
    fn a_tool_call_runs_in_the_requests_span() {
        let _guard = tracing::subscriber::set_default(tracing_subscriber::registry());
        let span = tracing::info_span!("request");
        let call = async {
            let name = tracing::Span::current().metadata().map(|m| m.name());
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "span": name }))))
        };
        let answer = run(tracing::Instrument::instrument(
            within(&slots(4), std::time::Duration::from_secs(1), "get_build", PastDeadline::Stop, call),
            span,
        ))
        .expect("an answer");
        let rmcp::model::CallToolResponse::Complete(result) = answer else { panic!("a complete answer") };
        assert_eq!(result.structured_content, Some(json!({ "span": "request" })));
    }

    /// The deadline counts from the request's start, so time spent receiving a large body comes out of it.
    #[test]
    fn the_deadline_counts_from_the_request_start() {
        let long_ago = std::time::Instant::now() - TOOL_DEADLINE;
        let quick = async {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            Ok(rmcp::model::CallToolResponse::Complete(structured(json!({ "ok": true }))))
        };
        let answer = run(within_deadline("upload_snapshots", long_ago, Slots::Tools, PastDeadline::Finish, quick))
            .expect("an answer");
        let rmcp::model::CallToolResponse::Complete(result) = answer else { panic!("a complete answer") };
        assert_eq!(result.is_error, Some(true), "no time left after a 25 second upload");
    }

    /// A 40-page change isn't hidden: the pages left out are named, by default and past a long `pages` list.
    #[test]
    fn get_snapshot_names_the_pages_it_leaves_images_out_for() {
        let changed: Vec<i32> = (0..40).collect();
        let wanted: Vec<i32> = changed.iter().take(DEFAULT_IMAGE_PAGES).copied().collect();
        assert_eq!(images_left_out(None, &changed, &wanted), (3..40).collect::<Vec<_>>());
        let asked: Vec<i32> = (10..20).collect();
        assert_eq!(images_left_out(Some(&asked), &changed, &asked[..MAX_IMAGE_PAGES]), (16..20).collect::<Vec<_>>());
        assert!(images_left_out(Some(&[1, 2]), &changed, &[1, 2]).is_empty());
        // Repeats count once: seven positions with one repeated leave nothing out.
        assert!(images_left_out(Some(&[1, 1, 2, 3, 4, 5, 6]), &changed, &[1, 2, 3, 4, 5, 6]).is_empty());
        assert!(images_left_out(None, &[0, 1], &[0, 1]).is_empty());
    }

    /// Every wait stays inside the tool deadline, which stays inside the request's 30 seconds; a larger `wait` is
    /// clamped, and the answer says so.
    #[test]
    fn download_build_never_waits_past_the_request_limit() {
        assert!(MAX_WAIT < TOOL_DEADLINE && TOOL_DEADLINE < std::time::Duration::from_secs(30));
        let (wait, note) = download_wait(Some(60));
        assert_eq!(wait, MAX_WAIT);
        assert!(note.is_some_and(|n| n.contains("at most 20 seconds") && n.contains("not 60")));
        assert_eq!(download_wait(Some(5)), (std::time::Duration::from_secs(5), None));
        assert_eq!(download_wait(None), (std::time::Duration::from_secs(10), None));
    }
}
