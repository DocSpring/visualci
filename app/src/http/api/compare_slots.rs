//! How many early comparisons (`POST /api/v1/builds/{pid}/compare`, [`super::builds::compare`]) one web process runs at
//! once, and what a request that finds none free is told (sc-10076).

use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How many compare requests one web process runs at once (`VISUALCI_COMPARE_CONCURRENCY`). Each downloads and diffs
/// files in the request (a few files of up to 64 MiB in flight, a diff holding both sides): with no bound across
/// builds, a handful of local runs comparing at once could pass a web pod's memory (sc-10076).
pub(super) fn compare_slots() -> &'static Arc<Semaphore> {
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

/// A slot in `slots`, waiting at most `wait`; `None` when none came free. Owned, so the comparison's blocking work can
/// hold it past the request (`crate::held_slot`): a client that disconnects mid-diff frees it only when the diff ends.
pub(super) async fn compare_slot(slots: &Arc<Semaphore>, wait: std::time::Duration) -> Option<OwnedSemaphorePermit> {
    tokio::time::timeout(wait, slots.clone().acquire_owned()).await.ok()?.ok()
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
}
