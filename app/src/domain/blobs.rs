//! Blob records: what's stored under each SHA-256, whether its bytes have arrived, and an image's size, pixel
//! fingerprint and preview (its average colour and ThumbHash, sc-10575), cached on first use.

use std::collections::HashMap;

use futures_util::stream::{self, StreamExt};
use laravel::db;
use laravel::model::update;

use crate::models::Blob;
use crate::storage::BlobStore;

/// Record a blob a client or renderer is about to upload (or already has). Returns it. A blob retention marked for
/// deletion loses the mark and counts as not uploaded, so the client uploads it again. Registering also renews
/// `updated_at` (at most hourly), and retention doesn't mark a blob registered in the last day, so a file a build is
/// about to name is never deleted under it.
///
/// # Errors
/// On a database error.
pub async fn register(sha256: &str, size: i64, content_type: &str) -> laravel::Result<Blob> {
    db::query!(
        "INSERT INTO blobs (sha256, size, content_type) VALUES ({sha256}, {size}, {content_type}) \
         ON CONFLICT (sha256) DO UPDATE SET deleting = false, updated_at = now(), \
           uploaded_at = CASE WHEN blobs.deleting THEN NULL ELSE blobs.uploaded_at END \
         WHERE blobs.deleting OR blobs.updated_at < now() - interval '1 hour'"
    )
    .insert()
    .await?;
    Blob::find_or_fail(sha256.to_string()).await
}

/// A file a client is about to name: its hash, size and content type.
pub struct NewBlob {
    pub sha256: String,
    pub size: i64,
    pub content_type: String,
}

/// [`register`] for many files at once, in two statements whatever their number: the upsert, and one read of every row
/// back, by hash. A hash listed twice is registered once, with its first size and content type.
///
/// # Errors
/// On a database error.
pub async fn register_many(files: &[NewBlob]) -> laravel::Result<std::collections::HashMap<String, Blob>> {
    let mut seen = std::collections::HashSet::new();
    let mut files: Vec<&NewBlob> = files.iter().filter(|f| seen.insert(f.sha256.as_str())).collect();
    // In hash order, as every multi-row write of `blobs` is, so two registrations naming the same files lock their
    // rows in the same order and never deadlock (`storage::texts::rows`).
    files.sort_by(|a, b| a.sha256.cmp(&b.sha256));
    let mut out = std::collections::HashMap::with_capacity(files.len());
    // Three bindings a file: well inside PostgreSQL's 65,535.
    for chunk in files.chunks(10_000) {
        db::query!(
            "INSERT INTO blobs (sha256, size, content_type) VALUES {...chunk(sha256, size, content_type)} \
             ON CONFLICT (sha256) DO UPDATE SET deleting = false, updated_at = now(), \
               uploaded_at = CASE WHEN blobs.deleting THEN NULL ELSE blobs.uploaded_at END \
             WHERE blobs.deleting OR blobs.updated_at < now() - interval '1 hour'"
        )
        .insert()
        .await?;
        let shas: Vec<String> = chunk.iter().map(|f| f.sha256.clone()).collect();
        out.extend(
            Blob::query().filter(Blob::sha256.is_in(shas)).get().await?.into_iter().map(|b| (b.sha256.clone(), b)),
        );
    }
    Ok(out)
}

/// Mark the files a bundle stored as uploaded, a thousand to a statement, in hash order (as every multi-row write of
/// `blobs`): two bundles holding the same files lock them alike.
///
/// # Errors
/// On a database error.
pub async fn mark_stored(stored: &mut [(String, u64)]) -> laravel::Result<()> {
    stored.sort_unstable();
    for chunk in stored.chunks(1000) {
        let rows = serde_json::Value::Array(
            chunk
                .iter()
                .map(|(sha256, size)| serde_json::json!({ "sha256": sha256, "size": i64::try_from(*size).unwrap_or(i64::MAX) }))
                .collect(),
        )
        .to_string();
        db::query!(
            "UPDATE blobs SET uploaded_at = now(), size = s.size, updated_at = now() \
             FROM jsonb_to_recordset({rows}::jsonb) AS s(sha256 text, size bigint) \
             WHERE blobs.sha256 = s.sha256 AND (blobs.uploaded_at IS NULL OR blobs.deleting)"
        )
        .update()
        .await?;
    }
    Ok(())
}

/// The source fingerprint a snapshot of this kind gets from its blob, when the server knows it: an image's pixel
/// fingerprint, a PDF's fingerprint (the renderer's), and a text's SHA-256 (always known).
#[must_use]
pub fn known_fingerprint(kind: &str, blob: Option<&Blob>, sha256: &str) -> Option<String> {
    match kind {
        "text" => Some(sha256.to_string()),
        "image" => blob.and_then(|b| b.pixel_fingerprint.clone()),
        "document" => blob.and_then(|b| b.pdf_fingerprint.clone()),
        _ => None,
    }
}

/// A blob's preview field (`color`, `thumbhash`) as a gallery manifest gives it: none when it hasn't one yet, or
/// when the file couldn't be read (empty).
#[must_use]
pub fn preview(value: Option<&str>) -> Option<String> {
    value.filter(|v| !v.is_empty()).map(str::to_string)
}

#[must_use]
pub fn is_uploaded(blob: &Blob) -> bool {
    blob.uploaded_at.is_some() && !blob.deleting
}

/// Which of these blobs exist (retention deletes old ones).
///
/// # Errors
/// On a database error.
pub async fn existing(shas: &[String]) -> laravel::Result<std::collections::HashSet<String>> {
    let mut out = std::collections::HashSet::new();
    for chunk in shas.chunks(10_000) {
        out.extend(Blob::query().filter(Blob::sha256.is_in(chunk.to_vec())).get().await?.into_iter().map(|b| b.sha256));
    }
    Ok(out)
}

/// Blobs [`confirm_uploads`] checks in the store at once.
const CONFIRM_CONCURRENCY: usize = 16;

/// Check the store for blobs not yet confirmed, and mark the ones that arrived with bytes matching their hash (one
/// stored with bytes that don't match is deleted, to be uploaded again; one the store can't find is left alone).
/// Returns the hashes still missing. The rows are read in one
/// query, so a build whose files are all stored already costs no request to the store and no query per file.
///
/// # Errors
/// On a database or storage error.
pub async fn confirm_uploads(store: &BlobStore, hashes: &[String]) -> laravel::Result<Vec<String>> {
    let mut rows = HashMap::new();
    for chunk in hashes.chunks(10_000) {
        rows.extend(
            Blob::query()
                .filter(Blob::sha256.is_in(chunk.to_vec()))
                .get()
                .await?
                .into_iter()
                .map(|b| (b.sha256.clone(), b)),
        );
    }
    // Each blob not yet confirmed is checked once, [`CONFIRM_CONCURRENCY`] at a time, and the confirmed ones recorded in
    // a few statements: one at a time, a render's 144 page images took past the web server's 30 s limit (5 Dec 2026).
    let mut wanted: Vec<String> =
        hashes.iter().filter(|sha| rows.get(*sha).is_some_and(|blob| !is_uploaded(blob))).cloned().collect();
    wanted.sort_unstable();
    wanted.dedup();
    let checked: Vec<_> = stream::iter(wanted)
        .map(|sha| async move {
            let size = store.verify(&sha).await;
            (sha, size)
        })
        .buffer_unordered(CONFIRM_CONCURRENCY)
        .collect()
        .await;
    let mut confirmed: HashMap<String, i64> = HashMap::new();
    for (sha, size) in checked {
        if let Some(size) = size? {
            confirmed.insert(sha, i64::try_from(size).unwrap_or(i64::MAX));
        }
    }
    let now = laravel::now().timestamp();
    let mut updates: Vec<(String, i64)> = confirmed.iter().map(|(sha, size)| (sha.clone(), *size)).collect();
    updates.sort_unstable(); // in hash order, as `register_many`'s upsert
    for chunk in updates.chunks(5_000) {
        // An UPDATE ... FROM VALUES locks rows in its plan's order, which a hash join makes the table's: run again
        // if two writers met (sc-11754)
        super::outage::retry_contended(|| {
            db::query!(
                "UPDATE blobs b SET uploaded_at = {now}, size = v.size, updated_at = {now} \
                 FROM (VALUES {...chunk(0, 1)}) AS v (sha256, size) WHERE b.sha256 = v.sha256"
            )
            .update()
        })
        .await?;
    }
    let missing = hashes
        .iter()
        .filter(|sha| match rows.get(*sha) {
            None => true,
            Some(blob) => !is_uploaded(blob) && !confirmed.contains_key(*sha),
        })
        .cloned()
        .collect();
    Ok(missing)
}

/// Store bytes the server produced itself (diff overlays) and record them.
///
/// # Errors
/// On a database or storage error.
pub async fn put(store: &BlobStore, bytes: Vec<u8>, content_type: &str) -> laravel::Result<Blob> {
    let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
    let sha256 = store.put(bytes, content_type).await?;
    let mut blob = register(&sha256, size, content_type).await?;
    if !is_uploaded(&blob) {
        let uploaded_at = Some(laravel::now().timestamp());
        update!(blob { uploaded_at }).await?;
    }
    Ok(blob)
}

/// An image file's pixel fingerprint, width and height.
pub type ImageInfo = (String, u32, u32);

/// What decoding an image file gives: its [`ImageInfo`], and what shows before it loads: its average colour
/// (`#rrggbb`, over white where transparent) and a ThumbHash of it (standard padded base64).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub info: ImageInfo,
    pub color: String,
    pub thumbhash: String,
}

/// Decode an image, fingerprint its pixels and take its preview. CPU-bound, so it runs on the blocking pool
/// ([`decode`]): it gets only the bytes, and calls nothing that needs the app's context (the database, the cache,
/// `laravel::now()`).
fn decode_image(sha256: &str, bytes: &[u8]) -> Result<Decoded, String> {
    // Read a row at a time: eight tall screenshots at once (`VISUALCI_FINGERPRINT_CONCURRENCY`) cost a few rows each,
    // not their full size (VISUALCI-PROD-SERVER-6).
    use base64::Engine as _;
    use visualci_core::image_hash::{describe_error, info};
    let read = info(bytes).map_err(|e| format!("{sha256}: {}", describe_error(bytes, &e)))?;
    let small = &read.preview;
    // At most 100 x 100, as ThumbHash's encoder asks (`visualci_core::image_preview`).
    let hash = thumbhash::rgba_to_thumb_hash(small.width as usize, small.height as usize, &small.rgba);
    Ok(Decoded {
        info: (read.fingerprint, read.width, read.height),
        color: small.hex(),
        thumbhash: base64::engine::general_purpose::STANDARD.encode(hash),
    })
}

/// [`decode_image`] off the async runtime's threads, so a large image (or hundreds of them) never stalls the other
/// work on the runtime, such as the processing lock's heartbeat.
async fn decode(sha256: String, bytes: Vec<u8>) -> Result<Decoded, String> {
    // The request's slot goes with the work (crate::held_slot).
    let held = crate::held_slot::for_blocking();
    tokio::task::spawn_blocking(move || {
        let _held = held;
        decode_image(&sha256, &bytes)
    })
    .await
    .map_err(|e| format!("decoding the image stopped: {e}"))?
}

/// The most bytes of image files [`fingerprint_files`] holds at once on a worker: decoding reads a row at a time, so
/// what a file costs is its download, up to 64 MiB, and eight of those would be half a worker's memory.
pub const FINGERPRINT_BUDGET_BYTES: u64 = 128 * 1024 * 1024;

/// Fingerprint image files, each given with its size: up to `concurrency` downloads (`fetch`) at a time and at most
/// `budget` bytes of them held (a file larger than that alone), in the calling task, each file decoded on the blocking
/// pool. A file's share of the budget is taken before it's downloaded and given back once it's decoded. Each file's
/// fingerprint, size and preview, or why it couldn't be read.
pub async fn fingerprint_files<F, Fut>(
    files: Vec<(String, u64)>,
    concurrency: usize,
    budget: u64,
    fetch: F,
) -> HashMap<String, Result<Decoded, String>>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = laravel::Result<Vec<u8>>>,
{
    // Counted in KiB, a semaphore's permits being a `u32`.
    let budget_kib = u32::try_from(budget.div_ceil(1024)).unwrap_or(u32::MAX).max(1);
    let room = std::sync::Arc::new(tokio::sync::Semaphore::new(budget_kib as usize));
    let (room, fetch) = (&room, &fetch);
    stream::iter(files)
        .map(|(sha, size)| async move {
            let kib = u32::try_from(size.div_ceil(1024)).unwrap_or(u32::MAX).clamp(1, budget_kib);
            // Never closed while this runs.
            let share = room.clone().acquire_many_owned(kib).await;
            let info = match fetch(sha.clone()).await {
                Ok(bytes) => decode(sha.clone(), bytes).await,
                Err(e) => Err(e.to_string()),
            };
            drop(share);
            (sha, info)
        })
        .buffer_unordered(concurrency.max(1))
        .collect()
        .await
}

/// Make sure each image snapshot's file has its pixel fingerprint and size on its row, reading the ones that don't
/// ([`image_infos_at`], several at once), so comparing the snapshots one after another finds them there rather than
/// downloading each in turn (a second build of 3,959 screenshots spent 143 s comparing, 6 Dec 2026). Failed and
/// removed snapshots, files never uploaded (`missing`) and files that can't be read are left for the comparison.
///
/// # Errors
/// On a database error.
pub async fn fill_infos(
    snapshots: &[crate::models::Snapshot],
    missing: &[String],
    store: &BlobStore,
    concurrency: usize,
) -> laravel::Result<()> {
    let images = snapshots.iter().filter(|s| s.kind == "image" && !matches!(s.state.as_str(), "failed" | "removed"));
    let mut shas: Vec<String> = images.filter_map(|s| s.source_blob.clone()).filter(|b| !missing.contains(b)).collect();
    shas.sort_unstable();
    shas.dedup();
    let mut unread = Vec::new();
    for chunk in shas.chunks(10_000) {
        let blobs = Blob::query().filter(Blob::sha256.is_in(chunk.to_vec())).get().await?;
        unread.extend(
            blobs.into_iter().filter(|b| b.pixel_fingerprint.is_none() || b.width.is_none() || b.height.is_none()),
        );
    }
    image_infos_at(unread, store, concurrency).await.map(|_| ())
}

/// Each image blob's pixel fingerprint and size: the one on its row, or computed from the file
/// ([`fingerprint_files`], `VISUALCI_FINGERPRINT_CONCURRENCY` at a time) and written to the rows in a few statements.
/// A fingerprint already on a row stays (only a missing size is added).
///
/// # Errors
/// On a database error. A file that can't be downloaded or decoded is its own `Err` in the map.
pub async fn image_infos(
    blobs: Vec<Blob>,
    store: &BlobStore,
) -> laravel::Result<HashMap<String, Result<ImageInfo, String>>> {
    let concurrency = laravel::config().section::<crate::config::Processing>().fingerprint_concurrency;
    image_infos_at(blobs, store, concurrency).await
}

/// [`image_infos`], downloading at most `concurrency` files at a time: fewer in the web process (a compare request)
/// than on a worker, since each file in flight is held whole (up to 64 MiB).
///
/// # Errors
/// On a database error, or the store out of reach ([`crate::storage::errors::StoreUnavailable`]).
pub async fn image_infos_at(
    blobs: Vec<Blob>,
    store: &BlobStore,
    concurrency: usize,
) -> laravel::Result<HashMap<String, Result<ImageInfo, String>>> {
    let mut infos = HashMap::new();
    let mut unread: Vec<(String, u64, Option<String>)> = Vec::new();
    for blob in blobs {
        match (&blob.pixel_fingerprint, blob.width, blob.height) {
            (Some(fp), Some(w), Some(h)) => {
                infos.insert(blob.sha256.clone(), Ok((fp.clone(), dimension(w), dimension(h))));
            }
            _ => unread.push((blob.sha256, u64::try_from(blob.size).unwrap_or(0), blob.pixel_fingerprint)),
        }
    }
    for (sha, read) in read_files(unread, store, concurrency).await? {
        infos.insert(sha, read.map(|d| d.info));
    }
    Ok(infos)
}

/// Each blob's preview where it has none yet (the previews job, `jobs::blob_previews`): its file decoded
/// ([`read_files`]) and its row given the preview, and its fingerprint and size where they're missing. How many got
/// one, and how many couldn't be read (marked, so they aren't tried again).
///
/// # Errors
/// On a database error, or the store out of reach.
pub async fn fill_previews(blobs: Vec<Blob>, store: &BlobStore, concurrency: usize) -> laravel::Result<(usize, usize)> {
    let unread = blobs
        .into_iter()
        .filter(|b| b.thumbhash.is_none())
        .map(|b| (b.sha256, u64::try_from(b.size).unwrap_or(0), b.pixel_fingerprint))
        .collect();
    let read = read_files(unread, store, concurrency).await?;
    let ok = read.values().filter(|r| r.is_ok()).count();
    Ok((ok, read.len() - ok))
}

/// Decode image files ([`fingerprint_files`]), each given with its size and the fingerprint its row already has, and
/// record what they give in a few statements: a fingerprint already on a row stays (only a missing size is added), and
/// the preview is added where the row has none. A file that can't be read gets an empty preview, so the previews job
/// doesn't try it again; its error is its own `Err` in the map.
///
/// # Errors
/// On a database error, or the store out of reach ([`crate::storage::errors::StoreUnavailable`]).
async fn read_files(
    files: Vec<(String, u64, Option<String>)>,
    store: &BlobStore,
    concurrency: usize,
) -> laravel::Result<HashMap<String, Result<Decoded, String>>> {
    if files.is_empty() {
        return Ok(HashMap::new());
    }
    let mut known: HashMap<String, Option<String>> = HashMap::new();
    let sized: Vec<(String, u64)> = files
        .into_iter()
        .map(|(sha, size, fp)| {
            known.insert(sha.clone(), fp);
            (sha, size)
        })
        .collect();
    // The store out of reach isn't the file's fault: the first such read ends the call as an outage
    // (`outage::store_unavailable`), so the run is tried again instead of failing the snapshot (7 Dec 2026).
    let outage: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let computed = fingerprint_files(sized, concurrency, FINGERPRINT_BUDGET_BYTES, |sha| {
        let outage = &outage;
        async move {
            let got = store.get(&sha).await;
            if let Err(e) = &got
                && super::outage::store_unavailable(e)
            {
                outage.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(|| e.to_string());
            }
            got
        }
    })
    .await;
    if let Some(message) = outage.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner) {
        return Err(crate::storage::errors::unavailable(message));
    }
    let mut out = HashMap::new();
    let mut rows: Vec<(String, String, i32, i32, String, String)> = Vec::new();
    let mut unreadable: Vec<String> = Vec::new();
    for (sha, read) in computed {
        let read = read.map(|mut d| {
            if let Some(fp) = known.get(&sha).cloned().flatten() {
                d.info.0 = fp;
            }
            d
        });
        match &read {
            Ok(Decoded { info: (fp, w, h), color, thumbhash }) => rows.push((
                sha.clone(),
                fp.clone(),
                i32::try_from(*w).unwrap_or(i32::MAX),
                i32::try_from(*h).unwrap_or(i32::MAX),
                color.clone(),
                thumbhash.clone(),
            )),
            Err(e) => {
                tracing::warn!(blob = %sha, error = %e, "an image file couldn't be fingerprinted");
                unreadable.push(sha.clone());
            }
        }
        out.insert(sha, read);
    }
    // In hash order (`computed` is a map): builds fingerprinting the same new images at once lock them alike.
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    unreadable.sort_unstable();
    for chunk in rows.chunks(5_000) {
        // Run again if two writers met (as `confirm_uploads`)
        super::outage::retry_contended(|| {
            db::query!(
                "UPDATE blobs b SET pixel_fingerprint = COALESCE(b.pixel_fingerprint, v.fingerprint), width = v.width, \
                   height = v.height, color = COALESCE(NULLIF(b.color, ''), v.color), \
                   thumbhash = COALESCE(NULLIF(b.thumbhash, ''), v.thumbhash), updated_at = now() \
                 FROM (VALUES {...chunk(0, 1, 2, 3, 4, 5)}) AS v (sha256, fingerprint, width, height, color, \
                   thumbhash) \
                 WHERE b.sha256 = v.sha256"
            )
            .update()
        })
        .await?;
    }
    for chunk in unreadable.chunks(10_000) {
        db::query!(
            "UPDATE blobs SET color = '', thumbhash = '', updated_at = now() \
             WHERE sha256 IN ({...chunk}) AND thumbhash IS NULL"
        )
        .update()
        .await?;
    }
    Ok(out)
}

fn dimension(n: i32) -> u32 {
    u32::try_from(n).unwrap_or(0)
}

/// The image's pixel fingerprint and size, computed (and cached on the row) on first use.
///
/// # Errors
/// When the blob is missing or isn't an image.
pub async fn image_info(blob: Blob, store: &BlobStore) -> laravel::Result<ImageInfo> {
    let sha = blob.sha256.clone();
    let mut infos = image_infos(vec![blob], store).await?;
    infos.remove(&sha).unwrap_or_else(|| Err(format!("{sha}: not read"))).map_err(laravel::Error::msg)
}
