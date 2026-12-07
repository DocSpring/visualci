//! How many comparisons computed in a request one web process runs at once: early comparisons (`POST
//! /api/v1/builds/{pid}/compare`, [`super::builds::compare`]) and the web app's "Compared with: previous build" view
//! (`ui::builds::show_snapshot`), and what a request that finds none free is told (sc-10076).

use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How many of those comparisons one web process runs at once (`VISUALCI_COMPARE_CONCURRENCY`). Each downloads and diffs
/// files in the request (a few files of up to 64 MiB in flight, a diff holding both sides): with no bound across
/// builds, a handful of local runs comparing at once could pass a web pod's memory (sc-10076).
pub fn compare_slots() -> &'static Arc<Semaphore> {
    static SLOTS: std::sync::LazyLock<Arc<Semaphore>> = std::sync::LazyLock::new(|| {
        let n = laravel::config().section::<crate::config::Processing>().compare_concurrency;
        Arc::new(Semaphore::new(n.max(1)))
    });
    &SLOTS
}

/// How long a compare request waits for a slot before it's answered 429: queued briefly rather than refused, inside the
/// request's 30 seconds with the build's own lock wait (`COMPARE_WAIT_SECONDS` in [`super::builds`]) and the comparison after it.
pub(super) const COMPARE_SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// How long the 429 asks the client to wait (`Retry-After`). The CLI tries ten times (nine waits), so a run rides out
/// about three minutes of a full server (8 s queued each try, 10 s or more between tries, with jitter) before it fails.
pub(super) const COMPARE_RETRY_SECS: u64 = 10;

/// A slot in `slots`, waiting at most `wait`; `None` when none came free.
async fn compare_slot(slots: &Arc<Semaphore>, wait: std::time::Duration) -> Option<OwnedSemaphorePermit> {
    tokio::time::timeout(wait, slots.clone().acquire_owned()).await.ok()?.ok()
}

/// Run `work` in a slot of `slots`, waiting at most `wait` for one; `None` when none came free. The slot goes with
/// `work`'s blocking work (`crate::held_slot`): a client that disconnects mid-diff frees it only when the diff ends.
pub(crate) async fn in_compare_slot<F: Future>(
    slots: &Arc<Semaphore>,
    wait: std::time::Duration,
    work: F,
) -> Option<F::Output> {
    let slot = compare_slot(slots, wait).await?;
    Some(crate::held_slot::scope(slot, work).await)
}

#[cfg(test)]
mod compare_slot_tests {
    use super::*;

    /// Two compare requests run at once; a third waits, and is answered busy if neither ends in time.
    #[test]
    fn a_third_compare_waits_then_is_refused() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().expect("a runtime");
        rt.block_on(async {
            let slots = Arc::new(Semaphore::new(2));
            let wait = std::time::Duration::from_millis(50);
            let first = compare_slot(&slots, wait).await;
            let second = compare_slot(&slots, wait).await;
            assert!(first.is_some() && second.is_some());
            assert!(compare_slot(&slots, wait).await.is_none(), "a third is refused while two run");
            drop(first);
            assert!(compare_slot(&slots, wait).await.is_some(), "and gets in once one ends");
        });
    }

    /// A compare whose client goes away while a diff runs keeps its slot until the diff ends: the diff can't be stopped
    /// and still holds its files.
    #[test]
    fn a_dropped_compares_diff_keeps_its_slot_until_it_ends() {
        let slots = Arc::new(Semaphore::new(1));
        let rt = tokio::runtime::Builder::new_multi_thread().enable_time().build().expect("a runtime");
        let (started, ended) = (Arc::new(std::sync::Barrier::new(2)), Arc::new(std::sync::Barrier::new(2)));
        let (start, end) = (started.clone(), ended.clone());
        rt.block_on(async {
            let compare = in_compare_slot(&slots, std::time::Duration::from_millis(50), async move {
                let held = crate::held_slot::for_blocking();
                tokio::task::spawn_blocking(move || {
                    let _held = held;
                    start.wait();
                    end.wait();
                })
                .await
                .ok();
            });
            let _ = tokio::time::timeout(std::time::Duration::from_millis(100), async {
                let _ = tokio::join!(compare, tokio::task::spawn_blocking(move || started.wait()));
            })
            .await;
        });
        assert_eq!(slots.available_permits(), 0, "the diff still holds the slot");
        ended.wait();
        for _ in 0..100 {
            if slots.available_permits() == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(slots.available_permits(), 1, "freed when the diff ended");
        rt.shutdown_background();
    }
}
