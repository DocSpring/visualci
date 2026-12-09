//! The gallery's cache: what a project publishes, computed once per project per web process while nothing it depends
//! on changed ([`published`]), and one computation per project at a time (a burst of requests on a cold cache waits
//! for the first). See [`super::gallery`].

use std::collections::HashMap;

use laravel::db;

use super::gallery::{Published, compute};
use crate::models::Project;

/// How long a computed gallery is reused when nothing it depends on changed.
const CACHE_FOR: std::time::Duration = std::time::Duration::from_secs(600);

/// The galleries computed lately, by project pid: what they were computed from, when, and the result.
type Cache = std::collections::HashMap<laravel::str::Uuid, (Vec<i64>, String, std::time::Instant, Published)>;

/// The longest a request waits for another's computation of the same gallery before computing it itself: past any
/// computation that isn't stuck, so a request behind one gets its result rather than computing again.
const WAIT_AT_MOST: std::time::Duration = std::time::Duration::from_secs(90);

/// A computation that failed, kept in its project's lock for the requests that were waiting for it.
#[derive(Clone)]
struct Failed {
    /// The database pool timed out ([`crate::http::busy`]): its waiters answer 503 as well.
    busy: bool,
    message: String,
}

impl Failed {
    fn error(&self) -> laravel::Error {
        let error = if self.busy {
            laravel::Error::from(laravel::db::sqlx::Error::PoolTimedOut)
        } else {
            laravel::Error::msg(self.message.clone())
        };
        error.context("computing the gallery (another request's computation, which failed)")
    }
}

/// What the last computation under a project's lock came to, and when: its value (shared with the requests that waited
/// for it) or its failure.
type Outcome = (std::time::Instant, Result<std::sync::Arc<dyn std::any::Any + Send + Sync>, Failed>);

type Lock = std::sync::Arc<tokio::sync::Mutex<Option<Outcome>>>;

/// Gallery computations under way, one lock per project with the number of requests holding or waiting for it.
static COMPUTING: std::sync::OnceLock<std::sync::Mutex<HashMap<laravel::str::Uuid, (Lock, usize)>>> =
    std::sync::OnceLock::new();

fn computing_map() -> std::sync::MutexGuard<'static, HashMap<laravel::str::Uuid, (Lock, usize)>> {
    COMPUTING.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A request's turn at its project's lock, counted while it lives, so the lock is forgotten with the last request
/// however that ends: done, failed or cancelled (a client that disconnects drops the request mid-computation).
struct Turn {
    pid: laravel::str::Uuid,
    lock: Lock,
}

impl Turn {
    fn new(pid: laravel::str::Uuid) -> Self {
        let mut map = computing_map();
        let entry = map.entry(pid).or_insert_with(|| (Lock::default(), 0));
        entry.1 += 1;
        Turn { pid, lock: entry.0.clone() }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut map = computing_map();
        if let Some(entry) = map.get_mut(&self.pid) {
            entry.1 -= 1;
            if entry.1 == 0 {
                map.remove(&self.pid);
            }
        }
    }
}

/// One computation per project at a time: a burst on a cold cache (a page's dozen thumbnails) waits for the first
/// and reads its result, instead of each resolving every baseline at once (the web pod's OOM of 9 Dec 2026).
/// `hit` reads the cache, and `compute` computes and caches. A request that waited for a computation gets what it came
/// to, its value or its error, even when the cache has moved on since (a build finished meanwhile): it never computes
/// again behind one. A request that comes after it uses the cache, or computes. A wait past [`WAIT_AT_MOST`] computes
/// on its own, so a stuck computation never holds the others' requests for good.
async fn one_at_a_time<T: Clone + Send + Sync + 'static>(
    pid: laravel::str::Uuid,
    hit: impl Fn() -> Option<T>,
    compute: impl std::future::Future<Output = laravel::Result<T>>,
) -> laravel::Result<(T, bool)> {
    let turn = Turn::new(pid);
    let asked = std::time::Instant::now();
    let mut held = tokio::time::timeout(WAIT_AT_MOST, turn.lock.clone().lock_owned()).await.ok();
    if let Some(v) = hit() {
        return Ok((v, false));
    }
    // A computation that finished while this request waited for it: its outcome
    if let Some((_, outcome)) = held.as_ref().and_then(|g| g.as_ref()).filter(|(at, _)| *at >= asked) {
        return match outcome {
            Ok(value) => value.downcast_ref::<T>().cloned().map(|v| (v, false)).ok_or_else(|| {
                laravel::Error::msg("computing the gallery: another request's result was of another type")
            }),
            Err(failed) => Err(failed.error()),
        };
    }
    COMPUTES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let computed = compute.await;
    if let Some(slot) = held.as_mut() {
        let outcome = match &computed {
            Ok(v) => Ok(std::sync::Arc::new(v.clone()) as std::sync::Arc<dyn std::any::Any + Send + Sync>),
            Err(e) => Err(Failed { busy: crate::http::busy(e), message: format!("{e:#}") }),
        };
        **slot = Some((std::time::Instant::now(), outcome));
    }
    // The lock (`held`) is released before the turn ends: locals drop in reverse order.
    Ok((computed?, true))
}

static COMPUTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many galleries this process has computed since it started ([`published`]'s cache misses), for the metrics.
#[must_use]
pub fn computes() -> u64 {
    COMPUTES.load(std::sync::atomic::Ordering::Relaxed)
}

/// What a project's gallery depends on that changes when it may: the default branch's newest completed CI build (the
/// gallery is built from those) and the newest baseline (an approval adds one; approvals are rare next to builds, and
/// one on a commit the default branch later takes in counts too). A pull request's build changes neither, so it never
/// makes the gallery compute again. A cheap indexed read, so every web process sees a change at once.
async fn inputs(project: &Project) -> laravel::Result<Vec<i64>> {
    let (id, branch) = (project.id, project.default_branch.as_str());
    let row = db::query!(
        "SELECT (SELECT COALESCE(MAX(id), 0) FROM builds WHERE project_id = {id} AND branch = {branch} AND mode = 'ci' \
                   AND state = 'completed') \
                  AS build, \
                (SELECT COALESCE(MAX(id), 0) FROM baselines WHERE project_id = {id}) AS baseline"
    )
    .select()
    .await?;
    let row = row.first().ok_or_else(|| laravel::Error::msg("no gallery inputs"))?;
    Ok(vec![row.try_get::<i64>("build")?, row.try_get::<i64>("baseline")?])
}

/// Everything a project publishes. Empty when its gallery is off or no default-branch build has one. Cached per web
/// process while its inputs (the newest completed CI build, the newest baseline, the default branch) stay the same,
/// for at most [`CACHE_FOR`]: computing it resolves baselines, and the gallery is public.
///
/// # Errors
/// On a database error.
pub async fn published(project: &Project) -> laravel::Result<Published> {
    Ok(published_computing(project).await?.0)
}

/// [`published`], and whether this call computed it (one of a burst does; the rest read its result).
///
/// # Errors
/// On a database error.
pub async fn published_computing(project: &Project) -> laravel::Result<(Published, bool)> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Cache>> = std::sync::OnceLock::new();
    if !project.gallery_enabled {
        return Ok((Published::default(), false));
    }
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(Cache::new()));
    let inputs = inputs(project).await?;
    let fresh = |e: &&(Vec<i64>, String, std::time::Instant, Published)| {
        e.0 == inputs && e.1 == project.default_branch && e.2.elapsed() < CACHE_FOR
    };
    let hit = || cache.lock().ok().and_then(|c| c.get(&project.pid).filter(fresh).map(|e| e.3.clone()));
    if let Some(p) = hit() {
        return Ok((p, false));
    }
    let computing = async {
        let computed = compute(project, None).await?;
        if let Ok(mut c) = cache.lock() {
            if c.len() > 10_000 {
                c.retain(|_, (_, _, at, _)| at.elapsed() < CACHE_FOR);
            }
            let at = std::time::Instant::now();
            c.insert(project.pid, (inputs.clone(), project.default_branch.clone(), at, computed.clone()));
        }
        Ok(computed)
    };
    // Boxed: the computation runs a gallery's whole history, and this is awaited inside requests and jobs (a sync
    // queue runs those inside the build's processing in tests).
    one_at_a_time(project.pid, hit, Box::pin(computing)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn computing_now(pid: laravel::str::Uuid) -> bool {
        computing_map().contains_key(&pid)
    }

    #[tokio::test]
    async fn a_request_cancelled_mid_computation_leaves_no_lock_behind() {
        let pid = laravel::str::Uuid::new_v4();
        let (started, finish) = (tokio::sync::Notify::new(), tokio::sync::Notify::new());
        let compute = async {
            started.notify_one();
            finish.notified().await;
            Ok(1)
        };
        let request = one_at_a_time(pid, || None, compute);
        tokio::select! {
            _ = request => panic!("it never finishes"),
            () = started.notified() => {}
        }
        // Dropped mid-computation, as when a client disconnects
        assert!(!computing_now(pid), "the cancelled request's lock is still in the map");
        assert_eq!(one_at_a_time(pid, || None, async { Ok(2) }).await.unwrap(), (2, true));
        assert!(!computing_now(pid));
    }

    #[tokio::test]
    async fn the_requests_waiting_for_a_computation_get_its_result_and_never_compute_again() {
        // The cache never hits: as when a build finishes mid-computation and the waiters' inputs no longer match
        let pid = laravel::str::Uuid::new_v4();
        let computed = &AtomicUsize::new(0);
        let slow = move || async move {
            computed.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            Ok::<u32, laravel::Error>(7)
        };
        let burst = futures_util::future::join_all((0..6).map(|_| one_at_a_time(pid, || None, slow()))).await;
        assert_eq!(computed.load(Ordering::Relaxed), 1, "a waiter computed again");
        let values: Vec<(u32, bool)> = burst.into_iter().map(Result::unwrap).collect();
        assert_eq!(values.iter().filter(|(_, mine)| *mine).count(), 1, "{values:?}");
        assert!(values.iter().all(|(v, _)| *v == 7), "{values:?}");
        // A request after it computes (its cache missed)
        assert_eq!(one_at_a_time(pid, || None, async { Ok(8) }).await.unwrap(), (8, true));
    }

    #[tokio::test]
    async fn the_requests_waiting_for_a_failed_computation_get_its_error_at_once() {
        let pid = laravel::str::Uuid::new_v4();
        let computed = &AtomicUsize::new(0);
        let fail = move || async move {
            computed.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            Err::<u32, _>(laravel::Error::from(laravel::db::sqlx::Error::PoolTimedOut))
        };
        let started = std::time::Instant::now();
        let burst = futures_util::future::join_all((0..6).map(|_| one_at_a_time(pid, || None, fail()))).await;
        assert_eq!(computed.load(Ordering::Relaxed), 1, "the waiters tried again");
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "{:?}", started.elapsed());
        for answer in &burst {
            assert!(crate::http::busy(answer.as_ref().expect_err("an error")), "still a 503");
        }
        assert!(!computing_now(pid));
        // A request after the failure tries again
        assert_eq!(one_at_a_time(pid, || None, async { Ok(3) }).await.unwrap(), (3, true));
    }
}
