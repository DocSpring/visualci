//! Previews for images that don't have one (sc-10575): each image snapshot's file gets its average colour and ThumbHash
//! ([`super::blobs::fill_previews`]) when processing first decodes it, and this fills in the rest, and the page images
//! a document's thumbnail can be (sc-11495; the renderer's pages are never decoded otherwise), every minute
//! ([`crate::jobs::blob_previews`]): the images stored before previews existed (the backfill), and any file processing
//! didn't decode.
//!
//! It walks the image snapshots by id, both ways from where it first started: down to the first snapshot (the
//! backfill, once), and up to the newest one settled for [`SETTLE_MINUTES`] (a snapshot still processing gets its
//! preview there). Where each walk has reached is kept in the cache; a lost cache starts both walks again from the
//! newest snapshot, which costs a few range reads of snapshots that have previews already. A step reads at most
//! [`STEP_FILES`] files without a preview from a range of [`STEP_SNAPSHOTS`] snapshots, and the walk moves past the
//! range once it has none left: a file that can't be read is marked, so it never holds a walk up.

use std::time::{Duration, Instant};

use laravel::db;
use laravel::time::ToSpan;

use crate::models::Blob;
use crate::storage::BlobStore;

/// How long one run starts new steps for: the job's timeout leaves room past it for the step under way.
pub const BUDGET: Duration = Duration::from_secs(40);
/// Snapshot ids a step covers.
const STEP_SNAPSHOTS: i64 = 2_000;
/// Files a step decodes at most.
const STEP_FILES: usize = 50;
/// Files decoded at once: few, beside the builds a worker processes.
const CONCURRENCY: usize = 2;
/// How old a snapshot is before the upward walk takes it: processing decodes a new one's file first.
const SETTLE_MINUTES: i64 = 15;
/// How far behind the upward walk may be (a settled snapshot it hasn't reached, this old) before the heartbeat fails.
pub const BEHIND_MINUTES: i64 = 60;

// Version 2 walks again from the newest snapshot, for the document pages version 1 didn't take (sc-11495).
pub const BELOW: &str = "blob-previews:2:below";
pub const ABOVE: &str = "blob-previews:2:above";

/// What a run did.
#[derive(Debug, Default)]
pub struct Run {
    pub filled: usize,
    pub unreadable: usize,
    /// Whether the backfill has reached the first snapshot.
    pub backfilled: bool,
    /// Whether a snapshot settled over [`BEHIND_MINUTES`] ago is still above the upward walk.
    pub behind: bool,
}

/// Fill previews for `budget` at most.
///
/// # Errors
/// On a database or cache error, or the store out of reach.
pub async fn run(store: &BlobStore, budget: Duration) -> laravel::Result<Run> {
    let started = Instant::now();
    let (mut below, mut above) = match (cursor(BELOW).await?, cursor(ABOVE).await?) {
        (Some(below), Some(above)) => (below, above),
        _ => {
            let top = db::query!("SELECT COALESCE(max(id), 0) FROM snapshots").scalar::<i64>().await?.unwrap_or(0);
            (top, top)
        }
    };
    let mut done = Run::default();
    while started.elapsed() < budget {
        let settled = settled_top(above, SETTLE_MINUTES).await?;
        let (lo, hi, up) = if settled > above {
            (above, settled.min(above + STEP_SNAPSHOTS), true)
        } else if below > 0 {
            ((below - STEP_SNAPSHOTS).max(0), below, false)
        } else {
            break;
        };
        let blobs = without_preview(lo, hi).await?;
        let full = blobs.len() >= STEP_FILES;
        let (filled, unreadable) = super::blobs::fill_previews(blobs, store, CONCURRENCY).await?;
        done.filled += filled;
        done.unreadable += unreadable;
        if !full {
            if up {
                above = hi;
            } else {
                below = lo;
            }
        }
        save(BELOW, below).await?;
        save(ABOVE, above).await?;
    }
    done.backfilled = below == 0;
    done.behind = settled_top(above, BEHIND_MINUTES).await? > above;
    Ok(done)
}

/// The newest snapshot above `above` created over `minutes` ago, else `above`: a range read of the snapshots above it.
async fn settled_top(above: i64, minutes: i64) -> laravel::Result<i64> {
    let top = db::query!(
        "SELECT max(id) FROM snapshots WHERE id > {above} AND created_at < now() - make_interval(mins => {minutes}::int)"
    )
    .scalar::<Option<i64>>()
    .await?
    .flatten();
    Ok(top.unwrap_or(above))
}

/// Up to [`STEP_FILES`] stored files without a preview, of snapshots with ids in `(lo, hi]`: an image snapshot's file,
/// and the page images a document's thumbnail can be (its first page, and its changed pages and those within
/// tolerance: `build_page`'s `thumb_of`), each side's.
async fn without_preview(lo: i64, hi: i64) -> laravel::Result<Vec<Blob>> {
    let limit = i64::try_from(STEP_FILES).unwrap_or(i64::MAX);
    let shas = db::query!(
        "SELECT b.sha256 FROM blobs b WHERE b.thumbhash IS NULL AND b.uploaded_at IS NOT NULL AND NOT b.deleting \
           AND b.sha256 IN (SELECT s.source_blob FROM snapshots s \
               WHERE s.id > {lo} AND s.id <= {hi} AND s.kind = 'image' AND s.source_blob IS NOT NULL \
             UNION ALL SELECT unnest(ARRAY[p.head_image, p.base_image]) FROM snapshot_pages p \
               WHERE p.snapshot_id > {lo} AND p.snapshot_id <= {hi} \
                 AND (p.position = 0 OR p.state IN ('changed', 'within_tolerance'))) \
         LIMIT {limit}"
    )
    .select_as::<String>()
    .await?;
    if shas.is_empty() {
        return Ok(Vec::new());
    }
    Blob::query().filter(Blob::sha256.is_in(shas)).get().await
}

async fn cursor(key: &str) -> laravel::Result<Option<i64>> {
    laravel::cache::get::<i64>(key).await
}

async fn save(key: &str, id: i64) -> laravel::Result<()> {
    laravel::cache::put(key, id, 365.days()).await
}
