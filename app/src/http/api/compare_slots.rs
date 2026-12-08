//! How many comparisons computed in a request one web process runs at once: early comparisons (`POST
//! /api/v1/builds/{pid}/compare`, [`super::builds::compare`]) and the web app's "Compared with: previous build" view
//! (`ui::builds::show_snapshot`), and what a request that finds none free is told (sc-10076). Visitors to a public
//! project share them without queueing ahead of members or taking their last free slot ([`in_visitor_slot`]).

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

/// How often a visitor's view looks for a free slot while it waits ([`in_visitor_slot`]).
const VISITOR_POLL: std::time::Duration = std::time::Duration::from_millis(200);

/// Visitors' comparisons: one at a time, so they hold at most one compare slot between them.
fn visitors() -> &'static Arc<Semaphore> {
    static VISITORS: std::sync::LazyLock<Arc<Semaphore>> = std::sync::LazyLock::new(|| Arc::new(Semaphore::new(1)));
    &VISITORS
}

/// A free slot of `slots` (`total` in all) for a visitor, with the visitors' turn: none while another visitor
/// compares, and none that would leave members without a free slot, unless there's only one slot in all.
fn visitor_slot(
    turns: &Arc<Semaphore>,
    slots: &Arc<Semaphore>,
    total: usize,
) -> Option<(OwnedSemaphorePermit, OwnedSemaphorePermit)> {
    let turn = turns.clone().try_acquire_owned().ok()?;
    // Taken, then checked: a member taking a slot meanwhile can't leave the visitor with the last one.
    let slot = slots.clone().try_acquire_owned().ok()?;
    (total < 2 || slots.available_permits() >= 1).then_some((turn, slot))
}

/// [`in_compare_slot`] for someone who isn't a member of the project (a public project's visitor, signed in or not).
/// It never joins the queue for a slot, so it never gets ahead of a member's comparison waiting there. Visitors compare
/// one at a time and leave a slot free, so a member's comparison finds one unless other members hold the rest (with a
/// single slot in all, a visitor can take it while it's free). It looks again every [`VISITOR_POLL`] for at most
/// `wait`.
pub(crate) async fn in_visitor_slot<F: Future>(
    slots: &Arc<Semaphore>,
    wait: std::time::Duration,
    work: F,
) -> Option<F::Output> {
    let total = laravel::config().section::<crate::config::Processing>().compare_concurrency.max(1);
    visitor_slot_within(visitors(), slots, total, wait, work).await
}

async fn visitor_slot_within<F: Future>(
    turns: &Arc<Semaphore>,
    slots: &Arc<Semaphore>,
    total: usize,
    wait: std::time::Duration,
    work: F,
) -> Option<F::Output> {
    let deadline = tokio::time::Instant::now() + wait;
    let (turn, slot) = loop {
        if let Some(taken) = visitor_slot(turns, slots, total) {
            break taken;
        }
        if tokio::time::Instant::now() + VISITOR_POLL > deadline {
            return None;
        }
        tokio::time::sleep(VISITOR_POLL).await;
    };
    // The turn ends with the request; the slot with the diff it started (`held_slot`), which can be later.
    let _turn = turn;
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

    /// Visitors compare one at a time, leave a slot free for members (unless there's only one), never get ahead of a
    /// member waiting for one, and give up after their wait.
    #[test]
    fn visitors_leave_a_slot_for_members() {
        let rt =
            tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().expect("a runtime");
        rt.block_on(async {
            let wait = std::time::Duration::from_secs(10);
            let (turns, slots) = (Arc::new(Semaphore::new(1)), Arc::new(Semaphore::new(4)));
            let visitor = visitor_slot(&turns, &slots, 4).expect("free slots: a visitor gets one");
            assert!(visitor_slot(&turns, &slots, 4).is_none(), "a second visitor waits for the first");
            drop(visitor);
            let members: Vec<_> = (0..3).map(|_| slots.clone().try_acquire_owned().expect("a member")).collect();
            assert!(visitor_slot(&turns, &slots, 4).is_none(), "the last free slot stays for members");
            assert_eq!((turns.available_permits(), slots.available_permits()), (1, 1), "nothing kept on refusal");
            assert!(visitor_slot_within(&turns, &slots, 4, wait, async {}).await.is_none(), "it gives up");
            drop(members);

            // A member queued for the only free slot gets it ahead of a visitor polling for one.
            let slots = Arc::new(Semaphore::new(2));
            let held = slots.clone().try_acquire_owned().expect("one member comparing");
            let other = slots.clone().try_acquire_owned().expect("another");
            let queued = tokio::spawn({
                let slots = slots.clone();
                async move { slots.acquire_owned().await.is_ok() }
            });
            tokio::task::yield_now().await;
            drop(held);
            assert!(visitor_slot(&turns, &slots, 2).is_none(), "the freed slot went to the queued member");
            assert!(queued.await.expect("the member's task"));
            drop(other);

            // With one slot in all, a visitor takes it while it's free.
            let one = Arc::new(Semaphore::new(1));
            assert_eq!(visitor_slot_within(&turns, &one, 1, wait, async { 7 }).await, Some(7));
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
