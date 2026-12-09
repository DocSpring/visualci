//! Storing a checked bundle's files (`domain::bundles`): several at once, in a fixed amount of memory.
//!
//! An unpack cost about 0.28 s a file, every file waiting on the store in turn, so a burst of eight bundles of ~470
//! files kept the bundles worker busy for over 15 minutes (6 Dec 2026). Files now go to the store [`PUTS_AT_ONCE`] at a time.
//! What bounds memory is [`BUDGET_BYTES`]: a file's bytes are counted against it from before they're read until the
//! store has them, so the files read, waiting and being sent never hold more than the budget between them (a file
//! larger than the budget is held alone). Files the bucket already has are skipped unread.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use futures_util::StreamExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use visualci_core::bundle::{self, Limits};

/// How many files are sent to the store at once. Each write takes about a second however small the file (9 Dec 2026,
/// sc-11751: 256 files took 38.5 s eight at a time, slower than the client sending them one by one, 32 at once), and
/// memory is bounded by [`BUDGET_BYTES`], not by this.
pub const PUTS_AT_ONCE: usize = 32;
/// The most bytes of a bundle's files held in memory at once, from reading to stored (worker-bundles has 256 MiB).
pub const BUDGET_BYTES: u64 = 64 * 1024 * 1024;
/// The budget is counted in KiB, a semaphore's permits being a `u32`.
const BUDGET_KIB: u32 = (BUDGET_BYTES / 1024) as u32;

/// Read the bundle at `path` and send each file in `needed` (hash to content type) to the store with `put`, adding
/// each one stored (hash and size) to `stored` as it's stored. Stops at the first file `put` fails on: files still
/// being sent then are dropped unfinished and not added, for the next attempt to send again.
///
/// # Errors
/// The failed file and its error, or why reading stopped.
pub async fn store_files<F, Fut>(
    path: PathBuf,
    limits: Limits,
    needed: &HashMap<String, String>,
    stored: &mut Vec<(String, u64)>,
    put: F,
) -> Result<(), String>
where
    F: Fn(String, bytes::Bytes, String) -> Fut,
    Fut: Future<Output = laravel::Result<()>>,
{
    let budget = Arc::new(Semaphore::new(BUDGET_KIB as usize));
    // One file waiting between the reader and the sending, its share of the budget with it.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(String, Vec<u8>, OwnedSemaphorePermit)>(1);
    let wanted: HashSet<String> = needed.keys().cloned().collect();
    let (runtime, room) = (tokio::runtime::Handle::current(), budget.clone());
    let reader = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let input = std::io::BufReader::new(std::fs::File::open(&path).map_err(|e| e.to_string())?);
        bundle::for_each_wanted_file(
            input,
            limits,
            |name, size| {
                if !wanted.contains(name) {
                    return Ok(None);
                }
                let kib = u32::try_from(size.div_ceil(1024)).unwrap_or(u32::MAX).clamp(1, BUDGET_KIB);
                // Closed when storing stops, so a reader waiting for room ends.
                let share = runtime.block_on(room.clone().acquire_many_owned(kib));
                share.map(Some).map_err(|_| "storing stopped".to_string())
            },
            |name, bytes, share| {
                tx.blocking_send((name.to_string(), bytes, share)).map_err(|_| "storing stopped".to_string())
            },
        )
        .map_err(|e| match e {
            Ok(stopped) => stopped,
            Err(bad) => bad.to_string(),
        })
    });
    let mut sending = futures_util::stream::FuturesUnordered::new();
    let (mut read_all, mut failed) = (false, None);
    loop {
        tokio::select! {
            Some((sha256, size, sent)) = sending.next(), if !sending.is_empty() => match sent {
                Ok(()) => stored.push((sha256, size)),
                Err(e) => {
                    failed = Some(format!("storing {sha256} failed: {e}"));
                    break;
                }
            },
            file = rx.recv(), if !read_all && sending.len() < PUTS_AT_ONCE => match file {
                Some((sha256, bytes, share)) => {
                    let size = bytes.len() as u64;
                    let content_type = needed.get(&sha256).cloned().unwrap_or_default();
                    let sent = put(sha256.clone(), bytes.into(), content_type);
                    sending.push(async move {
                        let sent = sent.await;
                        drop(share);
                        (sha256, size, sent)
                    });
                }
                None => read_all = true,
            },
            else => break,
        }
    }
    budget.close();
    drop(sending);
    drop(rx);
    let read = reader.await.map_err(|e| format!("reading the bundle stopped: {e}"))?;
    if let Some(e) = failed {
        return Err(e);
    }
    // The file was read whole once already, so a second read that fails is the worker's disk, not the bundle.
    read
}
