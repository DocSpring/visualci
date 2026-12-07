//! The slot (a permit of a process-wide limit) that the running request holds, handed on to its work on blocking
//! threads. An MCP tool call (`mcp`) and an early comparison (`POST /api/v1/builds/{pid}/compare`) each take a slot so
//! that only a few run at once per web process. When the caller goes away (an MCP call stopped at its deadline, a
//! client that disconnects, a proxy that times out), the request's future is dropped, but work already on a blocking
//! thread (a decode, a diff, holding both files) can't be stopped and runs on with its memory. Each such closure takes
//! [`for_blocking`] with it, so the slot stays taken until that work really ends, and the limit goes on bounding the
//! memory in use (sc-10076, sc-10102).

use std::sync::Arc;

use tokio::sync::OwnedSemaphorePermit;

tokio::task_local! {
    static HELD: Arc<OwnedSemaphorePermit>;
}

/// Run `work` holding `slot`: [`for_blocking`] hands it on to its blocking work. The slot is freed once `work` ends or
/// is dropped and every blocking closure that took it has ended.
pub async fn scope<F: Future>(slot: OwnedSemaphorePermit, work: F) -> F::Output {
    let slot = Arc::new(slot);
    // Boxed: a comparison's or a tool call's future is large, and held inline in these wrappers it overflowed a test
    // thread's stack in CI's coverage build.
    let work = Box::pin(work);
    HELD.scope(slot.clone(), async move {
        let _slot = slot;
        work.await
    })
    .await
}

/// The running request's slot, if it holds one ([`scope`]), to move into a `spawn_blocking` closure. Outside one (a
/// job, the scheduler), `None`.
#[must_use]
pub fn for_blocking() -> Option<Arc<OwnedSemaphorePermit>> {
    HELD.try_with(Arc::clone).ok()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::sync::Semaphore;

    use super::*;

    /// A request dropped while its blocking work runs (a client that disconnects mid-diff) keeps its slot until that
    /// work ends.
    #[test]
    fn a_dropped_requests_blocking_work_keeps_its_slot_until_it_ends() {
        let slots = Arc::new(Semaphore::new(1));
        let rt = tokio::runtime::Builder::new_multi_thread().enable_time().build().expect("a runtime");
        let (started, ended) = (Arc::new(std::sync::Barrier::new(2)), Arc::new(std::sync::Barrier::new(2)));
        let (start, end) = (started.clone(), ended.clone());
        rt.block_on(async {
            let slot = slots.clone().acquire_owned().await.expect("a slot");
            let request = scope(slot, async move {
                let held = for_blocking();
                assert!(held.is_some(), "the request's slot is there to hand on");
                tokio::task::spawn_blocking(move || {
                    let _held = held;
                    start.wait();
                    end.wait();
                })
                .await
                .ok();
            });
            // The client goes away once the diff has started: the request's future is dropped.
            let _ = tokio::time::timeout(Duration::from_millis(100), async {
                let _ = tokio::join!(request, tokio::task::spawn_blocking(move || started.wait()));
            })
            .await;
        });
        assert_eq!(slots.available_permits(), 0, "the blocking work still holds the slot");
        ended.wait();
        for _ in 0..100 {
            if slots.available_permits() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(slots.available_permits(), 1, "freed when the blocking work ended");
        assert!(for_blocking().is_none(), "no slot outside a request");
        rt.shutdown_background();
    }
}
