//! Gallery thumbnails (sc-9484): a WebP copy, [`gallery::THUMB_WIDTH`] wide with the same aspect ratio, of each
//! published gallery screenshot wider than that (not of 2x copies), for the gallery libraries' cards. Only published
//! screenshots get one, never other snapshots.
//!
//! [`sync`] makes the missing ones and deletes those whose screenshot left the gallery (or all of them, once the gallery
//! is off). It runs in the background ([`crate::jobs::gallery_thumbs`]): after a default-branch CI build changes, when
//! the gallery is turned off, and when a manifest or thumbnail request finds one missing ([`request`]). Each is a blob
//! that a `gallery_thumbnails` row keeps: retention and project deletion leave a blob a row names alone, and deleting
//! the row here deletes the blob.

use std::collections::{HashMap, HashSet};

use laravel::db;

use super::gallery::{self, THUMB_WIDTH};
use crate::models::Project;
use crate::storage::BlobStore;

/// WebP quality for thumbnails: small, and still sharp for a card.
const QUALITY: f32 = 80.0;

/// A thumbnail's bytes and size, or `None` when the image isn't wider than [`THUMB_WIDTH`].
type Made = Option<(Vec<u8>, u32, u32)>;

/// Resize an image to [`THUMB_WIDTH`] wide, keeping its aspect ratio, and encode it as lossy WebP. CPU-bound: call it
/// on the blocking pool.
///
/// # Errors
/// When the bytes aren't an image.
pub fn make(bytes: &[u8]) -> Result<Made, String> {
    let image = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    if image.width() <= THUMB_WIDTH {
        return Ok(None);
    }
    let height = u32::try_from(
        (u64::from(image.height()) * u64::from(THUMB_WIDTH) + u64::from(image.width()) / 2) / u64::from(image.width()),
    )
    .unwrap_or(u32::MAX)
    .max(1);
    let small = image.resize_exact(THUMB_WIDTH, height, image::imageops::FilterType::Triangle).to_rgba8();
    let webp = webp::Encoder::from_rgba(small.as_raw(), THUMB_WIDTH, height).encode(QUALITY);
    Ok(Some((webp.to_vec(), THUMB_WIDTH, height)))
}

/// What a [`sync`] changed: the URLs whose answer changed (thumbnails made or deleted, and the manifest when any was).
#[derive(Debug, Default)]
pub struct Synced {
    pub made: usize,
    pub deleted: usize,
    pub urls: Vec<String>,
}

/// Make the thumbnails a project's published screenshots are missing, and delete those it no longer publishes.
///
/// # Errors
/// On a database or storage error. A screenshot that isn't a readable image is skipped and logged.
pub async fn sync(project: &Project) -> laravel::Result<Synced> {
    let published = gallery::published(project).await?;
    let have = gallery::thumbs(project.id).await?;
    let wanted: HashMap<&str, &gallery::Item> =
        published.items.iter().filter(|i| i.wants_thumb()).map(|i| (i.sha256.as_str(), i)).collect();
    let mut changed: Vec<String> = Vec::new();
    let mut out = Synced::default();

    let missing: Vec<&gallery::Item> = wanted.values().filter(|i| !have.contains_key(&i.sha256)).copied().collect();
    if !missing.is_empty() {
        let store = BlobStore::current().await?;
        for item in missing {
            let bytes = store.get(&item.sha256).await?;
            let sha = item.sha256.clone();
            let made = tokio::task::spawn_blocking(move || make(&bytes))
                .await
                .map_err(|e| laravel::Error::msg(format!("making a thumbnail stopped: {e}")))?;
            let (webp, width, height) = match made {
                Ok(Some(m)) => m,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(sha256 = sha, error = %e, "gallery thumbnail: not an image");
                    continue;
                }
            };
            let (width, height) = (i32::try_from(width).unwrap_or(i32::MAX), i32::try_from(height).unwrap_or(i32::MAX));
            let blob = super::blobs::put(&store, webp, "image/webp").await?;
            let (project_id, thumb, bytes) = (project.id, blob.sha256.clone(), blob.size);
            db::query!(
                "INSERT INTO gallery_thumbnails (project_id, source_sha256, thumb_sha256, width, height, bytes) \
                 VALUES ({project_id}, {sha}, {thumb}, {width}, {height}, {bytes}) ON CONFLICT DO NOTHING"
            )
            .insert()
            .await?;
            out.made += 1;
            changed.push(item.thumb_path());
        }
    }

    let gone: Vec<String> = have.keys().filter(|sha| !wanted.contains_key(sha.as_str())).cloned().collect();
    if !gone.is_empty() {
        let project_id = project.id;
        let rows = db::query!(
            "DELETE FROM gallery_thumbnails WHERE project_id = {project_id} AND source_sha256 IN ({...gone}) \
             RETURNING thumb_sha256"
        )
        .select()
        .await?;
        let thumbs: HashSet<String> = rows.iter().filter_map(|r| r.try_get::<String>("thumb_sha256").ok()).collect();
        out.deleted = rows.len();
        delete_blobs(thumbs.into_iter().collect()).await?;
        // A thumbnail URL that answered before: the screenshot may still be published (a new version, whose thumbnail
        // was made above) or gone.
        let old: HashSet<&str> = gone.iter().map(String::as_str).collect();
        changed.extend(
            published
                .items
                .iter()
                .filter(|i| i.wants_thumb() && old.contains(i.sha256.as_str()))
                .map(|i| i.thumb_path()),
        );
    }

    if out.made + out.deleted > 0 {
        let org = crate::models::Organization::find_or_fail(project.organization_id).await?;
        let app_url = crate::http::api::builds::app_url();
        out.urls.push(gallery::manifest_url(&app_url, &org.slug, &project.slug));
        changed.sort();
        changed.dedup();
        out.urls.extend(changed.iter().map(|p| gallery::item_url(&app_url, &org.slug, &project.slug, p)));
    }
    Ok(out)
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
/// that found a thumbnail missing calls it.
///
/// # Errors
/// When the job can't be queued.
pub async fn request(project_id: i64) -> laravel::Result<()> {
    static LAST: std::sync::OnceLock<std::sync::Mutex<HashMap<i64, std::time::Instant>>> = std::sync::OnceLock::new();
    const EVERY: std::time::Duration = std::time::Duration::from_secs(300);
    {
        let mut last = LAST.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        if last.get(&project_id).is_some_and(|at| now.duration_since(*at) < EVERY) {
            return Ok(());
        }
        if last.len() > 10_000 {
            last.retain(|_, at| now.duration_since(*at) < EVERY);
        }
        last.insert(project_id, now);
    }
    crate::jobs::gallery_thumbs::SyncGalleryThumbs { project_id }.dispatch().await?;
    Ok(())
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

    #[test]
    fn a_screenshot_640_px_wide_or_less_has_none() {
        assert!(make(&png(640, 2000)).unwrap().is_none());
        assert!(make(&png(390, 844)).unwrap().is_none());
        assert!(make(b"not an image").is_err());
    }
}
