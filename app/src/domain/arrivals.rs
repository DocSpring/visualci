//! Files a client would be asked to upload that the store has already (sc-11751). A blob is otherwise confirmed only
//! when a build naming it is processed, so a run started just after another, before that one's build was processed,
//! was asked for 97 of its 100 files again.

use std::collections::HashSet;
use std::time::Duration;

use laravel::db;

use super::snapshots::{Registered, SnapshotParams};
use crate::storage::BlobStore;

/// The longest a registration waits on the store, and the most bytes it reads there.
const BUDGET: Duration = Duration::from_secs(5);
const MAX_BYTES: i64 = 64 * 1024 * 1024;

/// The files of these registrations the client would be asked for ([`Registered::needs_upload`]) that an earlier
/// request (another run, shard or build) registered and the store now holds with matching bytes: they're confirmed
/// now ([`super::blobs::confirm_uploads`]), and the client isn't asked for them. Rows written in the last second aren't
/// looked up: this request's new files (so a first upload costs the store nothing), and every row its registration just
/// unmarked from retention's deletion (`blobs::register_many` stamps them), which are uploaded again as before. Smallest first, up to
/// [`MAX_BYTES`] (by their declared sizes) in [`BUDGET`]; the rest, or all of them when the store is slow or
/// fails, are asked for as before.
///
/// # Errors
/// On a database error.
pub async fn of(
    store: &BlobStore,
    registered: &[Registered],
    params: &[SnapshotParams],
) -> laravel::Result<HashSet<String>> {
    let wanted: Vec<String> =
        registered.iter().zip(params).filter(|(r, _)| r.needs_upload).map(|(_, p)| p.sha256.clone()).collect();
    let (mut candidates, mut bytes, mut past_budget) = (Vec::new(), 0, 0_usize);
    for chunk in wanted.chunks(10_000) {
        let rows = db::query!(
            "SELECT sha256, size FROM blobs WHERE sha256 IN ({...chunk}) AND uploaded_at IS NULL AND NOT deleting \
               AND updated_at < now() - interval '1 second' ORDER BY size"
        )
        .select()
        .await?;
        for r in rows {
            bytes += r.try_get::<i64>("size")?;
            if bytes > MAX_BYTES {
                past_budget += 1;
                continue;
            }
            candidates.push(r.try_get::<String>("sha256")?);
        }
    }
    if candidates.is_empty() {
        if past_budget > 0 {
            tracing::info!(past_budget, "arrivals: every file past the byte budget, all asked for");
        }
        return Ok(HashSet::new());
    }
    let started = std::time::Instant::now();
    let checked = tokio::time::timeout(BUDGET, super::blobs::confirm_uploads(store, &candidates)).await;
    let looked_up = candidates.len();
    let Ok(missing) = checked else {
        tracing::info!(
            looked_up,
            past_budget,
            ms = started.elapsed().as_millis(),
            "arrivals: timed out, all asked for"
        );
        return Ok(HashSet::new());
    };
    // A store that fails is no reason to fail the registration: the files are asked for, as before.
    let missing: HashSet<String> = match missing {
        Ok(missing) => missing.into_iter().collect(),
        Err(error) => {
            tracing::warn!(looked_up, %error, "arrivals: the store failed, all asked for");
            return Ok(HashSet::new());
        }
    };
    let arrived: HashSet<String> = candidates.into_iter().filter(|sha| !missing.contains(sha)).collect();
    tracing::info!(
        looked_up,
        confirmed = arrived.len(),
        not_there = looked_up - arrived.len(),
        past_budget,
        ms = started.elapsed().as_millis(),
        "arrivals: confirmed files an earlier request sent"
    );
    Ok(arrived)
}
