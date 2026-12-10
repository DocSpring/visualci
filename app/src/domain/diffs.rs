//! Image diffs, cached by (base image, head image, options and mask): the same pair is never diffed twice.

use laravel::db;
use laravel::model::update;
use visualci_core::config::ImageMask;
use visualci_core::diff::{DiffOptions, DiffResult};

use crate::models::Diff;
use crate::storage::BlobStore;

/// The cache key: the algorithm, the options, and a hash of the mask when there is one.
#[must_use]
pub fn options_key(options: &DiffOptions, mask: &ImageMask) -> String {
    let key = format!(
        "{}/t{}/aa{}",
        visualci_core::diff::ALGORITHM,
        options.threshold,
        u8::from(options.ignore_anti_aliasing)
    );
    match mask.key() {
        Some(m) => format!("{key}/m{m}"),
        None => key,
    }
}

#[must_use]
pub fn result(diff: &Diff) -> Option<DiffResult> {
    serde_json::from_value(diff.result.clone()).ok()
}

/// A stored diff's result with its regions as they're shown ([`visualci_core::diff::shown_regions`]): what every
/// surface that sends regions out (the review page, the MCP and API, a PR comment's images, a download) uses, so they
/// agree whatever version of the diff stored them. `base` and `head` are the two images' sizes; without both, the
/// regions are as stored.
#[must_use]
pub fn shown(mut result: DiffResult, base: Option<[i32; 2]>, head: Option<[i32; 2]>) -> DiffResult {
    let size = |s: [i32; 2]| Some((u32::try_from(s[0]).ok()?, u32::try_from(s[1]).ok()?));
    if let (Some(base), Some(head)) = (base.and_then(size), head.and_then(size)) {
        result.regions = visualci_core::diff::shown_regions(&result.regions, base, head);
    }
    result
}

/// [`shown`], with the two images' sizes looked up by their SHA-256s.
pub async fn shown_for(diff: &Diff, base: Option<&str>, head: Option<&str>) -> laravel::Result<Option<DiffResult>> {
    let Some(r) = result(diff) else { return Ok(None) };
    if !r.size_changed {
        return Ok(Some(r));
    }
    let named: Vec<String> = [base, head].into_iter().flatten().map(str::to_owned).collect();
    let blobs = crate::models::Blob::query().filter(crate::models::Blob::sha256.is_in(named)).get().await?;
    let size = |sha: Option<&str>| {
        let b = blobs.iter().find(|b| Some(b.sha256.as_str()) == sha)?;
        Some([b.width?, b.height?])
    };
    Ok(Some(shown(r, size(base), size(head))))
}

#[must_use]
pub fn is_change(diff: &Diff) -> bool {
    diff.size_changed || diff.changed_pixels > 0
}

/// A page's state when its diff isn't a change: `masked` when it differs only inside the masked areas, else
/// `within_threshold`.
#[must_use]
pub fn unchanged_state(diff: &Diff) -> &'static str {
    if result(diff).is_some_and(|r| r.masked_pixels > 0) { "masked" } else { "within_threshold" }
}

/// A page's state from its diff and the tolerance in force: `changed`, or the reason it isn't one. A page within
/// `max_changed` is `within_tolerance`, unless it changed size: that always counts.
#[must_use]
pub fn state_of(diff: &Diff, max_changed: Option<visualci_core::tolerance::MaxChanged>) -> &'static str {
    if !is_change(diff) {
        return unchanged_state(diff);
    }
    let pixels = u64::try_from(diff.changed_pixels).unwrap_or(0);
    if !diff.size_changed && max_changed.is_some_and(|m| m.allows(pixels, diff.changed_fraction)) {
        return "within_tolerance";
    }
    "changed"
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
    mask: &ImageMask,
    made_by: Option<i64>,
) -> laravel::Result<Diff> {
    let key = options_key(&options, mask);
    let stale = match find(base_image, head_image, &key).await? {
        Some(diff) if diff.overlay_blob.is_some() || result(&diff).is_none_or(|r| r.is_identical()) => {
            mark_used(diff.id).await?;
            return Ok(diff);
        }
        other => other,
    };
    let (base_bytes, head_bytes) = (store.get(base_image).await?, store.get(head_image).await?);
    let mask = mask.clone();
    // Read a row at a time, so a tall full-page screenshot costs a few rows of memory (VISUALCI-PROD-SERVER-6).
    // The request's slot goes with the work (an MCP call, a compare): one stopped or dropped stays counted until the
    // diff ends.
    let held = crate::held_slot::for_blocking();
    // A panic or a failure inside names the images and the build (VISUALCI-PROD-SERVER-M)
    let hub = sentry::Hub::current();
    let mut tags = vec![("diff.base_image", base_image.to_owned()), ("diff.head_image", head_image.to_owned())];
    tags.extend(made_by.map(|build| ("diff.build_id", build.to_string())));
    let (outcome, overlay_png) = laravel::task::spawn_blocking(move || {
        let _held = held;
        crate::reporting::tagged(&hub, &tags, || {
            visualci_core::diff::diff_files(&base_bytes, &head_bytes, options, &mask).map_err(|e| e.to_string())
        })
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("diffing {base_image} and {head_image}: {e}")))?
    .map_err(|e| laravel::Error::msg(format!("diffing {base_image} and {head_image}: {e}")))?;

    // A call stopped here (an MCP read past its deadline) leaves the overlay's blob with no diff row naming it:
    // retention deletes blobs nothing has named for a day (retention::prune), so nothing is kept for good.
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
           fingerprint, result, overlay_blob, made_by_build_id) \
         VALUES ({base_image}, {head_image}, {key}, {changed_pixels}, {fraction}, {size_changed}, {fingerprint}, \
           {json}, {overlay_blob}, {made_by}) \
         ON CONFLICT (base_image, head_image, options_key) DO NOTHING"
    )
    .insert()
    .await?;
    find(base_image, head_image, &key).await?.ok_or_else(|| laravel::Error::msg("the diff vanished after its insert"))
}
