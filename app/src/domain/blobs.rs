//! Blob records: what's stored under each SHA-256, whether its bytes have arrived, and an image's size and pixel
//! fingerprint (cached on first use).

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

/// Check the store for blobs not yet confirmed, and mark the ones that arrived with bytes matching their hash (one
/// that doesn't match is deleted, to be uploaded again). Returns the hashes still missing.
///
/// # Errors
/// On a database or storage error.
pub async fn confirm_uploads(store: &BlobStore, hashes: &[String]) -> laravel::Result<Vec<String>> {
    let mut missing = Vec::new();
    for sha256 in hashes {
        let Some(mut blob) = Blob::find(sha256.clone()).await? else {
            missing.push(sha256.clone());
            continue;
        };
        if is_uploaded(&blob) {
            continue;
        }
        if let Some(size) = store.verify(sha256).await? {
            let uploaded_at = Some(laravel::now().timestamp());
            let size = i64::try_from(size).unwrap_or(i64::MAX);
            update!(blob { uploaded_at, size }).await?;
        } else {
            missing.push(sha256.clone());
        }
    }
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

/// The image's pixel fingerprint and size, computed (and cached on the row) on first use.
///
/// # Errors
/// When the blob is missing or isn't an image.
pub async fn image_info(mut blob: Blob, store: &BlobStore) -> laravel::Result<(String, u32, u32)> {
    if let (Some(fp), Some(w), Some(h)) = (&blob.pixel_fingerprint, blob.width, blob.height) {
        return Ok((fp.clone(), u32::try_from(w).unwrap_or(0), u32::try_from(h).unwrap_or(0)));
    }
    let bytes = store.get(&blob.sha256).await?;
    let image = visualci_core::image_hash::decode(&bytes)
        .map_err(|e| laravel::Error::msg(format!("{}: {e}", blob.sha256)))?
        .to_rgba8();
    let fp = visualci_core::image_hash::fingerprint_rgba(&image);
    let (w, h) = image.dimensions();
    let pixel_fingerprint = Some(fp.clone());
    let (width, height) = (Some(i32::try_from(w).unwrap_or(i32::MAX)), Some(i32::try_from(h).unwrap_or(i32::MAX)));
    update!(blob { pixel_fingerprint, width, height }).await?;
    Ok((fp, w, h))
}
