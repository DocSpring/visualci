//! A pull request comment's images ([`super::pr_comment`]): each changed page's, made by
//! [`super::comment_images`], stored once per diff and linked for a week.

use laravel::db;

use crate::models::SnapshotPage;
use crate::storage::BlobStore;

/// A changed page's comment images, as week-long links.
#[derive(Default)]
pub(super) struct PageImages {
    pub boxed: Option<String>,
    pub closeup: Option<(String, String)>,
    pub moved: bool,
    /// The rows of a page too tall to show whole that its boxed image shows ([`super::comment_images::Images::rows`]).
    pub rows: Option<[u32; 3]>,
}

/// A changed page's comment images ([`super::comment_images`]) as week-long links: its page with the changes boxed, and
/// the before and after close-ups of its largest change. Made once per diff and kept on it (`diffs.comment_images`), so
/// retention keeps them with the diff's overlay and a project's purge deletes them; made again when retention has
/// deleted them. A page without a diff, or whose images are gone or don't decode, has none, and so does one whose
/// images couldn't be made or stored: the comment goes out without them.
pub(super) async fn images(store: &BlobStore, page: &SnapshotPage) -> laravel::Result<PageImages> {
    let Some(diff_id) = page.diff_id.filter(|_| page.state == "changed") else { return Ok(PageImages::default()) };
    let Some(diff) = crate::models::Diff::find(diff_id).await? else { return Ok(PageImages::default()) };
    let made: Option<Kept> = diff.comment_images.as_ref().and_then(|v| serde_json::from_value(v.clone()).ok());
    // Those remembered by an earlier version are made again: it made fewer pages' images (a page past `MAX_PIXELS` had
    // none before sc-10986), and didn't keep the rows a tall page's image shows
    if let Some(Kept { shas, moved, rows, .. }) = made.filter(|k| k.version >= KEPT_VERSION) {
        // None to make: its overlay doesn't decode, or is too big and won't stream (its blobs never change)
        if shas.is_empty() {
            return Ok(PageImages::default());
        }
        let shown = links(store, &shas, moved, rows).await?;
        if shown.boxed.is_some() {
            return Ok(shown);
        }
    }
    let (shas, moved, rows, complete) = match make_images(store, page, &diff).await {
        Ok(Some(made)) => made,
        Ok(None) => return Ok(PageImages::default()),
        Err(e) => {
            tracing::warn!(diff_id, error = %e, "couldn't make a comment's images; the comment goes without them");
            return Ok(PageImages::default());
        }
    };
    // Kept only when every source was there: a store that failed to answer once mustn't leave the diff without its
    // close-ups for good
    if complete {
        let kept = serde_json::json!({ "shas": shas, "moved": moved, "rows": rows, "version": KEPT_VERSION });
        if let Err(e) = db::query!("UPDATE diffs SET comment_images = {kept} WHERE id = {diff_id}").update().await {
            tracing::warn!(diff_id, error = %e, "couldn't keep a comment's images");
        }
    }
    links(store, &shas, moved, rows).await
}

/// `diffs.comment_images`.
#[derive(serde::Deserialize)]
struct Kept {
    shas: Vec<String>,
    moved: bool,
    #[serde(default)]
    rows: Option<[u32; 3]>,
    /// The [`KEPT_VERSION`] that made them (0 before there was one).
    #[serde(default)]
    version: u32,
}

/// Raised when [`super::comment_images::render`] makes images that an earlier version's don't match, so they're made
/// again: 1 when a page too big to decode whole got its window and the rows a window shows were kept (sc-10986).
const KEPT_VERSION: u32 = 1;

async fn links(store: &BlobStore, shas: &[String], moved: bool, rows: Option<[u32; 3]>) -> laravel::Result<PageImages> {
    let boxed = embed(store, shas.first()).await?;
    let closeup = match (embed(store, shas.get(1)).await?, embed(store, shas.get(2)).await?) {
        (Some(before), Some(after)) => Some((before, after)),
        _ => None,
    };
    Ok(PageImages { boxed, closeup, moved, rows })
}

/// Render and store a changed page's comment images: their SHA-256s (the boxed page, then the before and after
/// close-ups when there are any), whether its content moved, the rows a tall page's image shows, and whether every
/// source image was there (the overlay, and the before and after the page has). `None` when the diff's result or every
/// image is gone; no SHA-256s when the page can't have any ([`super::comment_images::render`]).
async fn make_images(
    store: &BlobStore,
    page: &SnapshotPage,
    diff: &crate::models::Diff,
) -> laravel::Result<Option<(Vec<String>, bool, Option<[u32; 3]>, bool)>> {
    let Some(result) = crate::domain::diffs::result(diff) else { return Ok(None) };
    let fetch = |sha: Option<&String>| {
        let sha = sha.cloned();
        async move {
            match sha {
                Some(sha) => store
                    .get(&sha)
                    .await
                    .inspect_err(|e| tracing::warn!(sha, error = %e, "a comment image's source is gone"))
                    .ok(),
                None => None,
            }
        }
    };
    let overlay = fetch(diff.overlay_blob.as_ref()).await;
    let (base, head) = (fetch(page.base_image.as_ref()).await, fetch(page.head_image.as_ref()).await);
    let complete = overlay.is_some()
        && (page.base_image.is_none() || base.is_some())
        && (page.head_image.is_none() || head.is_some());
    // Without its overlay, the page's after image stands in
    let Some(shown) = overlay.or_else(|| head.clone()) else { return Ok(None) };
    let regions = result.regions;
    let rendered = tokio::task::spawn_blocking(move || {
        // It decodes the overlay whole: one whole-image decode at a time in the process (VISUALCI-PROD-SERVER-6).
        let _whole = visualci_core::image_hash::lock_whole_decodes();
        super::comment_images::render(&shown, base.as_deref(), head.as_deref(), &regions)
    })
    .await
    .map_err(|e| laravel::Error::msg(format!("rendering a comment's images stopped: {e}")))?;
    let Some(rendered) = rendered else {
        // Kept as none (when every source was there), so the next update of the comment doesn't fetch and refuse them
        // again (sc-10636)
        tracing::warn!(
            diff_id = diff.id,
            "a changed page without comment images: too big, or its overlay won't decode"
        );
        return Ok(Some((Vec::new(), false, None, complete)));
    };
    let mut shas = vec![crate::domain::blobs::put(store, rendered.boxed.0, rendered.boxed.1).await?.sha256];
    if let Some((before, after)) = rendered.closeup {
        shas.push(crate::domain::blobs::put(store, before.0, before.1).await?.sha256);
        shas.push(crate::domain::blobs::put(store, after.0, after.1).await?.sha256);
    }
    Ok(Some((shas, rendered.moved, rendered.rows, complete)))
}

/// A week-long URL for an image, unless retention has deleted it.
pub(super) async fn embed(store: &BlobStore, sha: Option<&String>) -> laravel::Result<Option<String>> {
    let Some(sha) = sha else { return Ok(None) };
    let kept: Option<bool> = db::query!("SELECT true FROM blobs WHERE sha256 = {sha}").scalar().await?;
    if kept.is_none() {
        return Ok(None);
    }
    Ok(Some(store.embed_url(sha)?))
}
