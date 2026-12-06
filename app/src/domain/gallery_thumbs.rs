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

/// How many thumbnails one [`sync`] works on at a time: their downloads and uploads overlap, while [`DECODES`] keeps
/// the decoding to one at a time.
const CONCURRENCY: usize = 4;

/// One decode and resize at a time in the whole process, whichever job or sync asks: a 1440x6000 screenshot takes
/// about 110 MB to decode and resize (a 1440x12000 one twice that), so four at once could pass the worker's memory
/// limit, and every retry would start the same four again. A decode abandoned by a job's timeout holds its permit
/// until it finishes, so the next job's decodes don't pile on top of it.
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
/// screenshots get one too.
pub const RULE: i16 = 2;

/// WebP's largest height: a thumbnail taller than this (a full-page shot over about 25 times as tall as it's wide) can't
/// be made.
const MAX_HEIGHT: u32 = 16_383;

/// A thumbnail's bytes and size, or `None` when there's none to make: the image is [`THUMB_WIDTH`] wide or narrower
/// and isn't a PNG worth a WebP copy ([`MIN_BYTES`], [`WORTH`]), or its thumbnail would be taller than WebP allows.
type Made = Option<(Vec<u8>, u32, u32)>;

/// Resize an image to [`THUMB_WIDTH`] wide, keeping its aspect ratio, and encode it as lossy WebP; a narrower image
/// keeps its size, and has a thumbnail only when it's a PNG of at least [`MIN_BYTES`] and the WebP is at most
/// [`WORTH`] of its bytes. CPU-bound: call it on
/// the blocking pool.
///
/// # Errors
/// When the bytes aren't an image (or one the decoder's limits refuse), or the encoder fails.
pub fn make(bytes: &[u8]) -> Result<Made, String> {
    // A small narrow shot is small enough already, and a narrow JPEG or WebP is lossy already: a second lossy copy at
    // the same size would only look worse. Found out from the header, before decoding the whole image.
    let reader =
        image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let png = reader.format() == Some(image::ImageFormat::Png);
    let narrow = reader.into_dimensions().map_err(|e| e.to_string())?.0 <= THUMB_WIDTH;
    if narrow && (bytes.len() < MIN_BYTES || !png) {
        return Ok(None);
    }
    let image = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let (width, height) = if narrow {
        (image.width(), image.height())
    } else {
        let height = u32::try_from(
            (u64::from(image.height()) * u64::from(THUMB_WIDTH) + u64::from(image.width()) / 2)
                / u64::from(image.width()),
        )
        .unwrap_or(u32::MAX)
        .max(1);
        (THUMB_WIDTH, height)
    };
    if height > MAX_HEIGHT {
        return Ok(None);
    }
    let small = if narrow {
        image.to_rgba8()
    } else {
        image.resize_exact(width, height, image::imageops::FilterType::Triangle).to_rgba8()
    };
    let webp = webp::Encoder::from_rgba(small.as_raw(), width, height)
        .encode_simple(false, QUALITY)
        .map_err(|e| format!("WebP encoding: {e:?}"))?;
    if narrow && !worth(webp.len(), bytes.len()) {
        return Ok(None);
    }
    Ok(Some((webp.to_vec(), width, height)))
}

/// Whether a same-size WebP of `webp` bytes is worth keeping beside an original of `original` bytes ([`WORTH`]).
const fn worth(webp: usize, original: usize) -> bool {
    webp * WORTH.1 <= original * WORTH.0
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
        out.urls.push(gallery::manifest_url(&app_url, &org.slug, &project.slug));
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
    let bytes = store.get(sha).await?;
    let sha = sha.to_string();
    let permit =
        DECODES.acquire().await.map_err(|e| laravel::Error::msg(format!("waiting to make a thumbnail: {e}")))?;
    let made = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        make(&bytes)
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("making a thumbnail stopped: {e}")))?;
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
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 90]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_wide_screenshot_becomes_a_640_px_webp_with_its_aspect_ratio() {
        let (webp, w, h) = make(&png(1440, 999)).unwrap().unwrap();
        assert_eq!((w, h), (640, 444));
        assert_eq!(image::guess_format(&webp).unwrap(), image::ImageFormat::WebP);
        let decoded = image::load_from_memory(&webp).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (640, 444));
    }

    /// A phone-like shot: rows of text-like noise on a plain background, which PNG keeps losslessly and WebP doesn't.
    fn busy_png(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(width, height, |x, y| {
            let ink = (y / 12) % 3 != 2 && (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 7 < 3;
            if ink { image::Rgb([30, 30, (x % 64) as u8]) } else { image::Rgb([250, 250, 250]) }
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn a_narrow_screenshot_becomes_a_webp_at_its_own_size_when_that_saves_enough() {
        let png = busy_png(390, 2000);
        let (webp, w, h) = make(&png).unwrap().unwrap();
        assert_eq!((w, h), (390, 2000));
        assert_eq!(image::guess_format(&webp).unwrap(), image::ImageFormat::WebP);
        assert!(webp.len() * 4 <= png.len() * 3, "{} of {} bytes", webp.len(), png.len());
        let (_, w, h) = make(&busy_png(640, 900)).unwrap().unwrap();
        assert_eq!((w, h), (640, 900), "640 px wide is narrow: kept at its size");
    }

    #[test]
    fn a_narrow_screenshot_a_webp_saves_little_on_has_none() {
        // A small PNG is small enough as it is, even when a WebP would be smaller.
        let small = png(390, 844);
        assert!(small.len() < MIN_BYTES, "{}", small.len());
        assert!(make(&small).unwrap().is_none());
        // One a WebP saves too little on: more than three quarters of the original's bytes.
        assert!(worth(75, 100) && !worth(76, 100));
        // Already a lossy WebP: a second lossy copy would only look worse.
        let (webp, _, _) = make(&busy_png(390, 1200)).unwrap().unwrap();
        assert!(make(&webp).unwrap().is_none());
        // A wide one still gets its 640 px thumbnail.
        let wide = image::load_from_memory(&busy_png(1440, 900)).unwrap().to_rgba8();
        let wide = webp::Encoder::from_rgba(wide.as_raw(), 1440, 900).encode_simple(false, QUALITY).unwrap().to_vec();
        assert_eq!(make(&wide).unwrap().map(|(_, w, h)| (w, h)), Some((640, 400)));
        assert!(make(b"not an image").is_err());
    }

    #[test]
    fn a_shot_too_tall_for_webp_has_none_instead_of_panicking() {
        // 700 x 18,000: its thumbnail would be 640 x 16,457, past WebP's 16,383.
        assert!(make(&png(700, 18_000)).unwrap().is_none());
        let (_, w, h) = make(&png(700, 17_900)).unwrap().unwrap();
        assert_eq!((w, h), (640, 16_366));
    }
}
