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

/// The longest a request waits for another's computation of the same gallery before computing it itself.
const WAIT_AT_MOST: std::time::Duration = std::time::Duration::from_secs(20);

type Lock = std::sync::Arc<tokio::sync::Mutex<()>>;

/// Gallery computations under way, one lock per project: [`published`] holds its project's while it computes.
static COMPUTING: std::sync::OnceLock<std::sync::Mutex<HashMap<laravel::str::Uuid, Lock>>> = std::sync::OnceLock::new();

/// The project's computation lock, made when none is held.
fn computing(pid: laravel::str::Uuid) -> Lock {
    let map = COMPUTING.get_or_init(Default::default);
    let mut map = map.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    map.entry(pid).or_default().clone()
}

/// Release the project's lock, and forget it when nobody else holds or waits for it.
fn done(pid: laravel::str::Uuid, lock: &Lock, held: Option<tokio::sync::OwnedMutexGuard<()>>) {
    drop(held);
    let map = COMPUTING.get_or_init(Default::default);
    let mut map = map.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Ours and the map's: nobody else has it.
    if std::sync::Arc::strong_count(lock) <= 2 {
        map.remove(&pid);
    }
}
static COMPUTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many galleries this process has computed since it started ([`published`]'s cache misses), for the metrics.
#[must_use]
pub fn computes() -> u64 {
    COMPUTES.load(std::sync::atomic::Ordering::Relaxed)
}

/// What a project's gallery depends on that changes when it may: its newest completed CI build and newest baseline (an
/// approval adds one). A cheap indexed read, so every web process sees a change at once.
async fn inputs(project: &Project) -> laravel::Result<Vec<i64>> {
    let id = project.id;
    let row = db::query!(
        "SELECT (SELECT COALESCE(MAX(id), 0) FROM builds WHERE project_id = {id} AND mode = 'ci' AND state = 'completed') \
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
    // One computation per project at a time: a burst on a cold cache (a page's dozen thumbnails) waits for the first
    // and reads its result, instead of each resolving every baseline at once (the web pod's OOM of 9 Dec 2026).
    // A wait past WAIT_AT_MOST computes on its own, so a stuck computation never holds the others' requests.
    let lock = computing(project.pid);
    let held = tokio::time::timeout(WAIT_AT_MOST, lock.clone().lock_owned()).await.ok();
    if let Some(p) = hit() {
        done(project.pid, &lock, held);
        return Ok((p, false));
    }
    COMPUTES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let computed = match compute(project, None).await {
        Ok(computed) => computed,
        Err(e) => {
            done(project.pid, &lock, held);
            return Err(e);
        }
    };
    // Cached before the lock is released, so the next waiter finds it
    if let Ok(mut c) = cache.lock() {
        if c.len() > 10_000 {
            c.retain(|_, (_, _, at, _)| at.elapsed() < CACHE_FOR);
        }
        c.insert(project.pid, (inputs, project.default_branch.clone(), std::time::Instant::now(), computed.clone()));
    }
    done(project.pid, &lock, held);
    Ok((computed, true))
}
