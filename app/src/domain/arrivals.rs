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
/// now ([`super::blobs::confirm_uploads`]), and the client isn't asked for them. Files registered in the last second
/// (this request's new ones) aren't looked up, so a first upload costs the store nothing. Smallest first, up to
/// [`MAX_BYTES`] in [`BUDGET`]; the rest, or all of them when the store is slow, are asked for as before.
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
    let (mut candidates, mut bytes) = (Vec::new(), 0);
    for chunk in wanted.chunks(10_000) {
        let rows = db::query!(
            "SELECT sha256, size FROM blobs WHERE sha256 IN ({...chunk}) AND uploaded_at IS NULL AND NOT deleting \
               AND created_at < now() - interval '1 second' ORDER BY size"
        )
        .select()
        .await?;
        for r in rows {
            bytes += r.try_get::<i64>("size")?;
            if bytes > MAX_BYTES {
                break;
            }
            candidates.push(r.try_get::<String>("sha256")?);
        }
    }
    if candidates.is_empty() {
        return Ok(HashSet::new());
    }
    let Ok(missing) = tokio::time::timeout(BUDGET, super::blobs::confirm_uploads(store, &candidates)).await else {
        return Ok(HashSet::new());
    };
    let missing: HashSet<String> = missing?.into_iter().collect();
    Ok(candidates.into_iter().filter(|sha| !missing.contains(sha)).collect())
}
