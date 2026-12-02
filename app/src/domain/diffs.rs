//! Image diffs, cached by (base image, head image, options): the same pair is never diffed twice.

use std::io::Cursor;

use laravel::db;
use laravel::model::update;
use visualci_core::diff::{DiffOptions, DiffResult};

use crate::models::Diff;
use crate::storage::BlobStore;

#[must_use]
pub fn options_key(options: &DiffOptions) -> String {
    format!("{}/t{}/aa{}", visualci_core::diff::ALGORITHM, options.threshold, u8::from(options.ignore_anti_aliasing))
}

#[must_use]
pub fn result(diff: &Diff) -> Option<DiffResult> {
    serde_json::from_value(diff.result.clone()).ok()
}

#[must_use]
pub fn is_change(diff: &Diff) -> bool {
    diff.size_changed || diff.changed_pixels > 0
}

async fn find(base_image: &str, head_image: &str, key: &str) -> laravel::Result<Option<Diff>> {
    Diff::query()
        .filter(Diff::base_image.eq(base_image) & Diff::head_image.eq(head_image) & Diff::options_key.eq(key))
        .first()
        .await
}

/// Note that a comparison reuses this diff now (at most once an hour): retention leaves its overlay alone for a day
/// after.
async fn mark_used(diff_id: i64) -> laravel::Result<()> {
    db::query!(
        "UPDATE diffs SET used_at = now() \
         WHERE id = {diff_id} AND (used_at IS NULL OR used_at < now() - interval '1 hour')"
    )
    .update()
    .await?;
    Ok(())
}

/// The diff of two images, computed (with its overlay stored as a blob) on first use. A diff whose overlay retention
/// deleted is computed again, and keeps its row.
///
/// # Errors
/// When an image is missing or can't be decoded.
pub async fn find_or_compute(
    store: &BlobStore,
    base_image: &str,
    head_image: &str,
    options: DiffOptions,
) -> laravel::Result<Diff> {
    let key = options_key(&options);
    let stale = match find(base_image, head_image, &key).await? {
        Some(diff) if diff.overlay_blob.is_some() || result(&diff).is_none_or(|r| r.is_identical()) => {
            mark_used(diff.id).await?;
            return Ok(diff);
        }
        other => other,
    };
    let (base_bytes, head_bytes) = (store.get(base_image).await?, store.get(head_image).await?);
    let (outcome, overlay_png) = laravel::task::spawn_blocking(move || -> Result<_, String> {
        let base = visualci_core::image_hash::decode(&base_bytes).map_err(|e| e.to_string())?.to_rgba8();
        let head = visualci_core::image_hash::decode(&head_bytes).map_err(|e| e.to_string())?.to_rgba8();
        let (outcome, overlay) = visualci_core::diff::diff(&base, &head, options);
        let overlay_png = if outcome.is_identical() {
            None
        } else {
            let mut png = Vec::new();
            overlay.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
            Some(png)
        };
        Ok((outcome, overlay_png))
    })
    .await
    .map_err(|e| laravel::Error::msg(e.to_string()))?
    .map_err(|e| laravel::Error::msg(format!("diffing {base_image} and {head_image}: {e}")))?;

    let overlay_blob = match overlay_png {
        Some(png) => Some(super::blobs::put(store, png, "image/png").await?.sha256),
        None => None,
    };
    if let Some(mut diff) = stale {
        update!(diff { overlay_blob }).await?;
        return Ok(diff);
    }
    let changed_pixels = i64::try_from(outcome.changed_pixels).unwrap_or(i64::MAX);
    let (fraction, size_changed, fingerprint) =
        (outcome.changed_fraction, outcome.size_changed, outcome.fingerprint.clone());
    let json = serde_json::to_value(&outcome).unwrap_or_default();
    db::query!(
        "INSERT INTO diffs (base_image, head_image, options_key, changed_pixels, changed_fraction, size_changed, \
           fingerprint, result, overlay_blob) \
         VALUES ({base_image}, {head_image}, {key}, {changed_pixels}, {fraction}, {size_changed}, {fingerprint}, \
           {json}, {overlay_blob}) \
         ON CONFLICT (base_image, head_image, options_key) DO NOTHING"
    )
    .insert()
    .await?;
    find(base_image, head_image, &key).await?.ok_or_else(|| laravel::Error::msg("the diff vanished after its insert"))
}
