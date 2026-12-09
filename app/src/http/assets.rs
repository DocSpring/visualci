//! The web app's built assets across a rollout. Each pod has only its own build's files in `public/assets`, named by
//! their content's hash. While a rollout runs, a page from one build can ask for its stylesheet or scripts from a pod of
//! the other, which doesn't have them: on 8 Dec 2026 a new user's first page loaded with no stylesheet that way, and they
//! left. So each web pod copies its assets into the store under `assets/<name>` as it boots ([`publish`]), and a pod
//! asked for an asset it doesn't have serves the store's copy ([`from_store`]). Both builds' files are then everywhere.
//! A name nobody stored is still a 404, counted in the metrics (`visualci_assets_missing_total`) and alerted on.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::storage::BlobStore;

/// How long a booting pod waits for its assets' copy before it starts serving: the copy must never keep a pod from
/// serving for long. Past it, the copy goes on in the background, up to [`PUBLISH_AT_MOST`].
pub const PUBLISH_WITHIN: Duration = Duration::from_secs(20);
/// The longest the copy runs, in the background past [`PUBLISH_WITHIN`], before it's given up as stuck (a cold store
/// on a new pod took over 20 s for about 25 files one at a time on 9 Dec 2026).
pub const PUBLISH_AT_MOST: Duration = Duration::from_secs(180);
/// Files written at once.
const AT_ONCE: usize = 8;

/// Requests for an asset that neither this pod nor the store had, since this process started.
static MISSING: AtomicU64 = AtomicU64::new(0);
/// Requests for an asset this pod didn't have, served from the store, since this process started.
static FROM_STORE: AtomicU64 = AtomicU64::new(0);

/// Names the store didn't have in the last [`MISS_TTL`], so junk names don't each cost a store read.
static MISSED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>> =
    std::sync::LazyLock::new(std::sync::Mutex::default);
const MISS_TTL: Duration = Duration::from_secs(30);
/// The most names [`MISSED`] holds; past it, it starts again.
const MISSED_MAX: usize = 1000;

fn missed_lately(name: &str) -> bool {
    let missed = MISSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    missed.get(name).is_some_and(|at| at.elapsed() < MISS_TTL)
}

fn remember_miss(name: &str) {
    let mut missed = MISSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if missed.len() >= MISSED_MAX {
        missed.clear();
    }
    missed.insert(name.to_owned(), std::time::Instant::now());
}

/// `(missing, from_store)` for the metrics.
#[must_use]
pub fn counts() -> (u64, u64) {
    (MISSING.load(Ordering::Relaxed), FROM_STORE.load(Ordering::Relaxed))
}

/// The store's key for an asset, or `None` for a name that isn't one of the build's own files: letters, digits, `.`,
/// `-` and `_`, not starting with a dot.
#[must_use]
pub fn key(name: &str) -> Option<String> {
    let valid = !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    valid.then(|| format!("assets/{name}"))
}

/// The content type for an asset's name, by its extension.
#[must_use]
pub fn content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).as_deref() {
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Copy the files in `dir` into the store: one listing of what's there, then the files it lacks (or has at another
/// size), [`AT_ONCE`] at a time. Names are content-hashed, so a name there at the same size is the same file. Returns
/// how many it wrote.
///
/// # Errors
/// When the folder can't be read, or the store can't be reached or refuses.
pub async fn publish_from(store: &BlobStore, dir: &std::path::Path) -> laravel::Result<usize> {
    use futures_util::{StreamExt, TryStreamExt};
    let stored = store.sizes_under("assets/").await?;
    let mut entries =
        tokio::fs::read_dir(dir).await.map_err(|e| laravel::Error::msg(format!("{}: {e}", dir.display())))?;
    let mut missing = Vec::new();
    while let Some(entry) = entries.next_entry().await.map_err(|e| laravel::Error::msg(e.to_string()))? {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(key) = key(&name) else { continue };
        let meta = entry.metadata().await.map_err(|e| laravel::Error::msg(e.to_string()))?;
        if meta.is_file() && stored.get(&key) != Some(&meta.len()) {
            missing.push((name, key, entry.path()));
        }
    }
    let wrote = missing.len();
    futures_util::stream::iter(missing)
        .map(|(name, key, path)| async move {
            let bytes = tokio::fs::read(&path).await.map_err(|e| laravel::Error::msg(e.to_string()))?;
            store.put_object(&key, bytes.into(), content_type(&name)).await
        })
        .buffer_unordered(AT_ONCE)
        .try_collect::<Vec<()>>()
        .await?;
    Ok(wrote)
}

/// A booting web pod's copy of `public/assets` into the store. The pod waits for it up to [`PUBLISH_WITHIN`], then
/// starts serving while the copy goes on in the background, up to [`PUBLISH_AT_MOST`]. A failure, or a copy past that,
/// is logged as an error (Sentry); the pod serves its own build's assets either way.
pub async fn publish() {
    let dir = laravel::config().app.public_path("assets");
    if !dir.is_dir() {
        return;
    }
    let started = std::time::Instant::now();
    let copy = async move {
        let copied = async { publish_from(&BlobStore::current().await?, &dir).await };
        let seconds = || started.elapsed().as_secs_f64();
        match tokio::time::timeout(PUBLISH_AT_MOST, copied).await {
            Ok(Ok(wrote)) => tracing::info!(wrote, seconds = seconds(), "copied this build's assets to the store"),
            Ok(Err(e)) => {
                tracing::error!(error = %e, "couldn't copy this build's assets to the store; serving without")
            }
            Err(_) => {
                tracing::error!(within = ?PUBLISH_AT_MOST, "copying this build's assets to the store took too long")
            }
        }
    };
    // In the app's context, so the store's settings are there after boot moves on
    let Some(context) = laravel::context::Context::current() else { return copy.await };
    let mut task = tokio::spawn(context.scope(copy));
    if tokio::time::timeout(PUBLISH_WITHIN, &mut task).await.is_err() {
        tracing::warn!(within = ?PUBLISH_WITHIN, "still copying this build's assets to the store; serving meanwhile");
    }
}

/// An asset this pod doesn't have (`/assets/<name>`), from the store: another build's file, during a rollout. Not
/// found, or not an asset's name, is a 404.
///
/// # Errors
/// A 404 when the store doesn't have it either; a 503 when the store can't be reached.
pub async fn from_store(name: &str) -> laravel::Result<laravel::http::Response> {
    let found = match key(name).filter(|_| !missed_lately(name)) {
        Some(key) => BlobStore::current().await?.get_object(&key).await.map_err(|e| {
            tracing::warn!(error = %e, name, "couldn't read an asset from the store");
            laravel::abort(503)
        })?,
        None => None,
    };
    let Some(bytes) = found else {
        MISSING.fetch_add(1, Ordering::Relaxed);
        if key(name).is_some() && !missed_lately(name) {
            tracing::warn!(name, "an asset neither this pod nor the store has");
            remember_miss(name);
        }
        return Err(laravel::abort(404));
    };
    FROM_STORE.fetch_add(1, Ordering::Relaxed);
    // Long-cached by `security_headers`, as the pod's own assets are
    Ok(laravel::http::Response::new(([(axum::http::header::CONTENT_TYPE, content_type(name))], bytes)))
}
