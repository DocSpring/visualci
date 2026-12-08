//! Gallery thumbnails (sc-9484): a WebP copy, [`gallery::THUMB_WIDTH`] wide with the same aspect ratio, of each
//! published gallery screenshot wider than that (not of 2x copies), for the gallery libraries' cards. A narrower one
//! (a phone's 390 px full-page shot) gets a WebP at its own size when it's a PNG of at least [`MIN_BYTES`] and the WebP
//! is at most [`WORTH`] of its bytes: about a third of a phone shot's PNG. Only published screenshots get one, never other snapshots.
//!
//! [`sync`] makes the missing ones and deletes those whose screenshot left the gallery (or all of them, once the gallery
//! is off), a few at a time and for a limited time per run ([`BUDGET`]): a gallery's first sync can have dozens to make,
//! and the job queues itself again for the rest. It runs in the background ([`crate::jobs::gallery_thumbs`]): after a default-branch CI build changes, when
//! the gallery is turned off, and when a manifest or thumbnail request finds one missing ([`request`]). Each is a blob
//! that a `gallery_thumbnails` row keeps: retention and project deletion leave a blob a row names alone, and deleting
//! the row here deletes the blob.

use std::collections::{HashMap, HashSet};

use laravel::db;

use super::gallery::{self, THUMB_WIDTH};
use crate::models::Project;
use crate::storage::BlobStore;

/// How long one [`sync`] starts new thumbnails for. Each takes a download, a decode, a resize, an encode and an upload
/// (a second or more on a busy worker), so a gallery's first sync, with dozens to make, is split across runs: the
/// job queues itself again while [`Synced::more`] says some are left (VISUALCI-PROD-SERVER-5: 48 in one run passed
/// the job's 1-minute timeout three times).
pub const BUDGET: std::time::Duration = std::time::Duration::from_secs(40);

/// How many thumbnails one [`sync`] works on at a time: their uploads and records overlap, while [`DECODES`] keeps
/// the downloads and decodes to one at a time.
const CONCURRENCY: usize = 4;

/// One screenshot downloaded and scaled at a time in the whole process, whichever job or sync asks: the permit is
/// taken before the download and dropped once the thumbnail is encoded, so a sync holds one source file and one
/// thumbnail's pixels however many it makes (VISUALCI-PROD-SERVER-9: four downloads waiting on the decode, and a
/// floating-point resize of each, took a worker past 512 MiB). A decode abandoned by a job's timeout holds its permit
/// until it finishes, so the next job's don't pile on top of it.
static DECODES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// WebP quality for thumbnails: small, and still sharp for a card.
const QUALITY: f32 = 80.0;

/// The smallest narrow screenshot that gets a thumbnail: a smaller one is small enough as it is.
const MIN_BYTES: usize = 16 * 1024;

/// The largest share of the original's bytes a same-size WebP of a narrow screenshot may be, as a fraction: a
/// bigger one isn't worth a second copy (the original is already small).
const WORTH: (usize, usize) = (3, 4);

/// The rule thumbnails are made under, recorded on each row. A row without a thumbnail from an older rule counts as
/// not tried ([`gallery::thumbs`]), so a screenshot an older rule made none of is tried again. Rule 2: narrow
/// screenshots get one too. Rule 3: a very wide or tall one is cropped to [`MAX_ASPECT`], so one too tall for WebP gets
/// one now (a wide one).
pub const RULE: i16 = 3;

/// The most a scaled thumbnail's source may be longer than it's wide, or wider than it's tall: an image wider than
/// [`THUMB_WIDTH`] past this shape is cropped to it from its top-left corner (where a page or a music score starts)
/// before it's scaled, so a card shows something recognisable rather than a sliver: a 24,000 x 500 score becomes a
/// 1,600 x 400 thumbnail of its first 2,000 pixels ([`WIDE_HEIGHT`]), not 640 x 13. A narrower image's thumbnail is a
/// lighter copy of the whole of it, never cropped. The full-size view shows the whole image.
const MAX_ASPECT: u32 = 4;

/// The height of a thumbnail of an image cropped sideways to [`MAX_ASPECT`] (a score), or the crop's own height when
/// it's less: a 2,000 x 500 crop becomes 1,600 x 400 rather than 640 x 160, which a gallery card filled at its width
/// (`cover`, about 380 x 240 CSS pixels, twice that on a high-density screen) would stretch about three times.
const WIDE_HEIGHT: u32 = 400;

/// WebP's largest height: a narrow image taller than this (a phone's very long full-page shot) gets no copy.
const MAX_HEIGHT: u32 = 16_383;

/// The most pixels a screenshot the decoder can't stream a row at a time (a JPEG, a WebP, an interlaced or 16-bit PNG)
/// may have: it's decoded whole, about 4 bytes a pixel and a copy, so this keeps one under about 130 MB. A browser's
/// PNG screenshot is streamed and needs no cap. A bigger one gets no thumbnail.
pub const MAX_WHOLE_PIXELS: u64 = 16_000_000;

/// A thumbnail's bytes and size, or `None` when there's none to make: the image is [`THUMB_WIDTH`] wide or narrower
/// and isn't a PNG worth a WebP copy ([`MIN_BYTES`], [`WORTH`]) or is taller than WebP allows ([`MAX_HEIGHT`]), or
/// it's too big to decode whole ([`MAX_WHOLE_PIXELS`]).
type Made = Option<(Vec<u8>, u32, u32)>;

/// The part of a `width` x `height` image a thumbnail shows, from its top-left corner: all of it, or as much as fits
/// [`MAX_ASPECT`].
pub fn shown_area(width: u32, height: u32) -> (u32, u32) {
    let w = width.min(height.saturating_mul(MAX_ASPECT));
    let h = height.min(w.saturating_mul(MAX_ASPECT));
    (w, h)
}

/// A thumbnail's pixels before they're encoded: RGBA, `width` x `height`. What [`make`] encodes as WebP, and what
/// anything else drawn from a thumbnail (a placeholder's colours) can start from.
pub struct Scaled {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The image was no wider than [`THUMB_WIDTH`], so this is all of it at its own size.
    pub narrow: bool,
}

/// Scale an image to a thumbnail: [`shown_area`] of one wider than [`THUMB_WIDTH`], scaled to that width with its
/// aspect ratio (or kept at its size, when the area is narrower; or to [`WIDE_HEIGHT`] tall when it was cropped
/// sideways), or all of a narrower one at its own size. `None`
/// when there's none to make: a narrow image that isn't a PNG of at least [`MIN_BYTES`] (a small one is small enough
/// as it is, a lossy one would only look worse) or is taller than WebP allows ([`MAX_HEIGHT`]), or one too big to
/// decode whole ([`MAX_WHOLE_PIXELS`]). CPU-bound: call it on the blocking pool. The pixels are read a row at a time where
/// the file allows ([`Rows`]) and averaged over the area each thumbnail pixel covers, so it holds one source row and
/// the thumbnail, never the whole image at full size or a floating-point copy of it.
///
/// [`Rows`]: visualci_core::image_hash::Rows
///
/// # Errors
/// When the bytes aren't an image (or one the decoder's limits refuse).
pub fn scale(bytes: &[u8]) -> Result<Option<Scaled>, String> {
    use visualci_core::image_hash::{Rows, RowsFailed, lock_whole_decodes};

    // Found out from the header, before decoding anything.
    let reader =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let png = reader.format() == Some(image::ImageFormat::Png);
    let streams = Rows::streams(bytes);
    // A file that won't stream is decoded whole: one of those at a time in the process, with the fingerprints'.
    let whole = (!streams).then(lock_whole_decodes);
    let (width, height) = if streams {
        let rows = Rows::open(bytes).map_err(|e| e.to_string())?;
        (rows.width(), rows.height())
    } else {
        reader.into_dimensions().map_err(|e| e.to_string())?
    };
    let narrow = width <= THUMB_WIDTH;
    if narrow && (bytes.len() < MIN_BYTES || !png || height > MAX_HEIGHT) {
        return Ok(None);
    }
    let (src_w, src_h) = if narrow { (width, height) } else { shown_area(width, height) };
    let (out_w, out_h) = if src_w <= THUMB_WIDTH {
        (src_w, src_h)
    } else if src_w < width {
        // Cropped sideways (a score): as tall as the crop, up to WIDE_HEIGHT, so a cover card stays sharp.
        let h = src_h.clamp(1, WIDE_HEIGHT);
        let w = u32::try_from((u64::from(src_w) * u64::from(h) + u64::from(src_h) / 2) / u64::from(src_h))
            .unwrap_or(u32::MAX)
            .max(1);
        (w, h)
    } else {
        let h = u32::try_from((u64::from(src_h) * u64::from(THUMB_WIDTH) + u64::from(src_w) / 2) / u64::from(src_w))
            .unwrap_or(u32::MAX)
            .max(1);
        (THUMB_WIDTH, h)
    };
    if !streams && u64::from(width) * u64::from(height) > MAX_WHOLE_PIXELS {
        return Ok(None);
    }
    let mut rows = Rows::open(bytes).map_err(|e| e.to_string())?;
    let rgba = match area_scale(&mut rows, (src_w, src_h), out_w, out_h) {
        Ok(small) => small,
        // The streaming decoder gave up part-way: decode it whole, as the fingerprints do, for the image crate's own
        // answer, within the same cap as any whole decode.
        Err(RowsFailed) => {
            drop(rows);
            if u64::from(width) * u64::from(height) > MAX_WHOLE_PIXELS {
                return Ok(None);
            }
            let _whole = whole.unwrap_or_else(lock_whole_decodes);
            let mut rows = Rows::decoded(bytes).map_err(|e| e.to_string())?;
            area_scale(&mut rows, (src_w, src_h), out_w, out_h).map_err(|_| "the image data is damaged".to_string())?
        }
    };
    Ok(Some(Scaled { rgba, width: out_w, height: out_h, narrow }))
}

/// An image's thumbnail ([`scale`]) encoded as lossy WebP. A narrow image's WebP, at its own size, is kept only when
/// it's at most [`WORTH`] of the original's bytes. CPU-bound: call it on the blocking pool.
///
/// # Errors
/// When the bytes aren't an image (or one the decoder's limits refuse), or the encoder fails.
pub fn make(bytes: &[u8]) -> Result<Made, String> {
    let Some(small) = scale(bytes)? else {
        return Ok(None);
    };
    let webp = webp::Encoder::from_rgba(&small.rgba, small.width, small.height)
        .encode_simple(false, QUALITY)
        .map_err(|e| format!("WebP encoding: {e:?}"))?;
    if small.narrow && !worth(webp.len(), bytes.len()) {
        return Ok(None);
    }
    Ok(Some((webp.to_vec(), small.width, small.height)))
}

/// Whether a same-size WebP of `webp` bytes is worth keeping beside an original of `original` bytes ([`WORTH`]).
const fn worth(webp: usize, original: usize) -> bool {
    webp * WORTH.1 <= original * WORTH.0
}

/// Shrink the top-left `area` of an image read a row at a time to `out_w` x `out_h` RGBA pixels, each the average of
/// the source area it covers (a box filter with fractional edges). Holds one row of sums per output row being filled,
/// and the output. Rows below the area aren't read.
fn area_scale(
    rows: &mut visualci_core::image_hash::Rows<'_>,
    area: (u32, u32),
    out_w: u32,
    out_h: u32,
) -> Result<Vec<u8>, visualci_core::image_hash::RowsFailed> {
    let (src_w, src_h) = (area.0 as usize, area.1 as usize);
    let whole_height = area.1 == rows.height();
    let (out_w, out_h) = (out_w as usize, out_h as usize);
    let sx = src_w as f64 / out_w as f64;
    let sy = src_h as f64 / out_h as f64;
    // For each output column, the source columns it covers and how much of each.
    let columns: Vec<Vec<(usize, f32)>> = (0..out_w)
        .map(|i| {
            let (a, b) = (i as f64 * sx, (i + 1) as f64 * sx);
            (a.floor() as usize..(b.ceil() as usize).min(src_w))
                .map(|x| (x, ((b.min(x as f64 + 1.0) - a.max(x as f64)) / sx) as f32))
                .filter(|&(_, w)| w > 0.0)
                .collect()
        })
        .collect();
    let mut out = vec![0u8; out_w * out_h * 4];
    let mut line = vec![0f32; out_w * 4];
    let mut sums = vec![0f32; out_w * 4];
    let mut next_out = 0usize;
    for y in 0..src_h {
        let row = rows.next_row()?;
        for (i, cols) in columns.iter().enumerate() {
            let px = &mut line[i * 4..i * 4 + 4];
            px.fill(0.0);
            for &(x, w) in cols {
                for (p, &v) in px.iter_mut().zip(&row[x * 4..x * 4 + 4]) {
                    *p += f32::from(v) * w;
                }
            }
        }
        // This source row covers [y, y + 1): add it to each output row it overlaps, writing out each one it completes.
        let (top, bottom) = (y as f64, (y + 1) as f64);
        while next_out < out_h {
            let (a, b) = (next_out as f64 * sy, (next_out + 1) as f64 * sy);
            let overlap = (b.min(bottom) - a.max(top)).max(0.0);
            if overlap > 0.0 {
                let w = (overlap / sy) as f32;
                for (s, l) in sums.iter_mut().zip(&line) {
                    *s += l * w;
                }
            }
            if b <= bottom + 1e-9 || y + 1 == src_h {
                let start = next_out * out_w * 4;
                for (o, s) in out[start..start + out_w * 4].iter_mut().zip(sums.iter_mut()) {
                    *o = s.round().clamp(0.0, 255.0) as u8;
                    *s = 0.0;
                }
                next_out += 1;
            } else {
                break;
            }
        }
    }
    // Read the rest of the file, as the whole-image decoder would, when every row was read: a cropped image's later
    // rows are never read, so there's nothing to finish.
    if whole_height {
        rows.finish()?;
    }
    Ok(out)
}

/// Download a screenshot with `fetch` and make its thumbnail on the blocking pool, holding [`DECODES`] from before the
/// download until the thumbnail is encoded: one screenshot's bytes and pixels at a time in the process. `Ok(Err(_))`
/// when the bytes are no image a thumbnail can be made of.
///
/// # Errors
/// When `fetch` fails, or the blocking thread stops.
pub async fn fetch_and_make<F>(fetch: F) -> laravel::Result<Result<Made, String>>
where
    F: std::future::Future<Output = laravel::Result<Vec<u8>>>,
{
    let permit =
        DECODES.acquire().await.map_err(|e| laravel::Error::msg(format!("waiting to make a thumbnail: {e}")))?;
    let bytes = fetch.await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        make(&bytes)
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("making a thumbnail stopped: {e}")))
}

/// What a [`sync`] changed: the URLs whose answer changed (thumbnails made, and the manifest when any was made or
/// deleted). A deleted thumbnail's URL is purged with its screenshot's, which left the gallery (the purge job compares
/// what the project published at its last purge with what it publishes now).
#[derive(Debug, Default)]
pub struct Synced {
    pub made: usize,
    pub deleted: usize,
    pub urls: Vec<String>,
    /// Missing thumbnails this sync didn't start before its budget ran out, after it recorded at least one: the next
    /// sync makes them. A sync whose every thumbnail failed says none are left, so a job never queues itself again
    /// for a failure that repeats; it fails and retries as before.
    pub more: bool,
}

/// Make the thumbnails a project's published screenshots are missing, and delete those it no longer publishes.
/// Thumbnails are made [`CONCURRENCY`] at a time, and new ones are started only until `budget` has passed (at least
/// one always is, so each sync makes progress); [`Synced::more`] says some are left for the next sync. Each thumbnail
/// is recorded as it's made, so a sync that stops part-way loses nothing. Deletions come first, and one screenshot
/// that fails doesn't stop the others: a screenshot none can be made of (too
/// tall for WebP, or not an image) gets a row saying so, so it isn't tried again, and one that failed for a passing
/// reason (the store) is tried by the next sync.
///
/// # Errors
/// On a database error, or after the others are done, the first passing failure (so the job tries again).
pub async fn sync(project: &Project, budget: std::time::Duration) -> laravel::Result<Synced> {
    use futures_util::StreamExt as _;

    let deadline = std::time::Instant::now() + budget;
    let published = gallery::published(project).await?;
    let have = gallery::thumbs(project.id).await?;
    let wanted: HashMap<&str, &gallery::Item> =
        published.items.iter().filter(|i| i.wants_thumb()).map(|i| (i.sha256.as_str(), i)).collect();
    // Screenshots a version recorded before their thumbnail was made (`gallery_versions`), whether the gallery still
    // publishes them or not.
    let for_versions: HashSet<String> = super::gallery_versions::thumbs_wanted(project.id).await?.into_iter().collect();
    let mut changed: Vec<String> = Vec::new();
    let mut out = Synced::default();
    let project_id = project.id;

    let gone: Vec<String> = have
        .keys()
        .filter(|sha| !wanted.contains_key(sha.as_str()) && !for_versions.contains(sha.as_str()))
        .cloned()
        .collect();
    if !gone.is_empty() {
        let rows = db::query!(
            "DELETE FROM gallery_thumbnails WHERE project_id = {project_id} AND source_sha256 IN ({...gone}) \
             RETURNING thumb_sha256"
        )
        .select()
        .await?;
        let thumbs: HashSet<String> =
            rows.iter().filter_map(|r| r.try_get::<Option<String>>("thumb_sha256").ok().flatten()).collect();
        out.deleted = thumbs.len();
        delete_blobs(thumbs.into_iter().collect()).await?;
    }

    let mut missing: Vec<&gallery::Item> = wanted.values().filter(|i| !have.contains_key(&i.sha256)).copied().collect();
    // In the gallery's order, so the cards a visitor sees first get theirs first.
    missing.sort_by(|a, b| a.path.cmp(&b.path));
    let mut versions_missing: Vec<&String> =
        for_versions.iter().filter(|sha| !have.contains_key(*sha) && !wanted.contains_key(sha.as_str())).collect();
    versions_missing.sort();
    let mut failed: Option<laravel::Error> = None;
    if !missing.is_empty() || !versions_missing.is_empty() {
        let store = BlobStore::current().await?;
        let store = &store;
        let total = missing.len() + versions_missing.len();
        // The published screenshots first, then the ones only a version keeps.
        let mut queue = missing
            .into_iter()
            .map(|i| (i.sha256.clone(), Some(i.clone())))
            .chain(versions_missing.into_iter().map(|sha| (sha.clone(), None)));
        let mut running = futures_util::stream::FuturesUnordered::new();
        let (mut started, mut recorded) = (0, 0);
        loop {
            while running.len() < CONCURRENCY && (started == 0 || std::time::Instant::now() < deadline) {
                let Some((sha, item)) = queue.next() else { break };
                started += 1;
                running.push(async move {
                    let result = make_one(store, project_id, &sha).await;
                    (sha, item, result)
                });
            }
            let Some((sha, item, result)) = running.next().await else { break };
            match result {
                Ok(true) => {
                    recorded += 1;
                    out.made += 1;
                    // A published screenshot's thumbnail URL changed; a version's manifest is cached briefly until its
                    // thumbnails are all in.
                    if let Some(item) = item {
                        changed.push(item.thumb_path());
                    }
                }
                Ok(false) => recorded += 1,
                Err(e) => {
                    tracing::warn!(project_id, sha256 = sha.as_str(), error = %e, "gallery thumbnail failed; tried again later");
                    failed.get_or_insert(e);
                }
            }
        }
        out.more = started < total && recorded > 0;
    }
    if !for_versions.is_empty() {
        super::gallery_versions::fill_thumbs(project_id).await?;
    }

    if out.made + out.deleted > 0 {
        let org = crate::models::Organization::find_or_fail(project.organization_id).await?;
        let app_url = crate::http::api::builds::app_url();
        out.urls.extend(gallery::manifest_urls(&app_url, &org.slug, &project.slug));
        out.urls.extend(changed.iter().map(|p| gallery::item_url(&app_url, &org.slug, &project.slug, p)));
    }
    match failed {
        Some(e) if out.urls.is_empty() && !out.more => Err(e),
        // What was made still gets purged; the next sync (the next build, or a request) tries the rest.
        _ => Ok(out),
    }
}

/// Make one screenshot's thumbnail and record it: `true` when one was made, `false` when none can be (recorded, so
/// it isn't tried again).
async fn make_one(store: &BlobStore, project_id: i64, sha: &str) -> laravel::Result<bool> {
    let made = fetch_and_make(store.get(sha)).await?;
    let sha = sha.to_string();
    let made = match made {
        Ok(made) => made,
        Err(e) => {
            tracing::warn!(project_id, sha256 = sha, error = %e, "gallery thumbnail: none can be made");
            None
        }
    };
    let rule = RULE;
    let Some((webp, width, height)) = made else {
        db::query!(
            "INSERT INTO gallery_thumbnails (project_id, source_sha256, rule) VALUES ({project_id}, {sha}, {rule}) \
             ON CONFLICT (project_id, source_sha256) DO UPDATE SET rule = EXCLUDED.rule \
             WHERE gallery_thumbnails.thumb_sha256 IS NULL"
        )
        .insert()
        .await?;
        return Ok(false);
    };
    let (width, height) = (i32::try_from(width).unwrap_or(i32::MAX), i32::try_from(height).unwrap_or(i32::MAX));
    let blob = super::blobs::put(store, webp, "image/webp").await?;
    let (thumb, bytes) = (blob.sha256.clone(), blob.size);
    db::query!(
        "INSERT INTO gallery_thumbnails (project_id, source_sha256, thumb_sha256, width, height, bytes, rule) \
         VALUES ({project_id}, {sha}, {thumb}, {width}, {height}, {bytes}, {rule}) \
         ON CONFLICT (project_id, source_sha256) DO UPDATE SET thumb_sha256 = EXCLUDED.thumb_sha256, \
           width = EXCLUDED.width, height = EXCLUDED.height, bytes = EXCLUDED.bytes, rule = EXCLUDED.rule \
         WHERE gallery_thumbnails.thumb_sha256 IS NULL"
    )
    .insert()
    .await?;
    Ok(true)
}

/// Delete thumbnail blobs no row names any more, as retention deletes a blob: marked, then its object and row deleted
/// under the row's lock, unless something named it meanwhile.
async fn delete_blobs(shas: Vec<String>) -> laravel::Result<()> {
    if shas.is_empty() {
        return Ok(());
    }
    let marked: Vec<String> = db::query!(
        "UPDATE blobs SET deleting = true, updated_at = now() WHERE sha256 IN ({...shas}) AND NOT deleting \
           AND NOT EXISTS (SELECT 1 FROM gallery_thumbnails t WHERE t.thumb_sha256 = blobs.sha256) \
           AND NOT EXISTS (SELECT 1 FROM gallery_version_items v WHERE v.thumb_sha256 = blobs.sha256) \
         RETURNING sha256"
    )
    .select()
    .await?
    .iter()
    .filter_map(|r| r.try_get::<String>("sha256").ok())
    .collect();
    let store = BlobStore::current().await.ok();
    for sha in &marked {
        if !matches!(super::retention::delete_marked(store.as_ref(), sha).await?, super::retention::Deleted::Yes) {
            db::query!("UPDATE blobs SET deleting = false WHERE sha256 = {sha} AND deleting").update().await?;
        }
    }
    Ok(())
}

/// Queue a [`sync`] for a project, at most once every few minutes per web process: a manifest or thumbnail request
/// that found a thumbnail missing calls it. A queue that refuses is logged, never an error: the public page keeps
/// working without the thumbnail.
pub async fn request(project_id: i64) {
    static LAST: std::sync::OnceLock<std::sync::Mutex<HashMap<i64, std::time::Instant>>> = std::sync::OnceLock::new();
    const EVERY: std::time::Duration = std::time::Duration::from_secs(300);
    {
        let mut last = LAST.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        if last.get(&project_id).is_some_and(|at| now.duration_since(*at) < EVERY) {
            return;
        }
        if last.len() > 10_000 {
            last.retain(|_, at| now.duration_since(*at) < EVERY);
        }
        last.insert(project_id, now);
    }
    if let Err(e) = (crate::jobs::gallery_thumbs::SyncGalleryThumbs { project_id }).dispatch().await {
        tracing::error!(project_id, error = %e, "couldn't queue the gallery thumbnails");
    }
}

#[cfg(test)]
#[path = "gallery_thumbs_tests.rs"]
mod tests;
