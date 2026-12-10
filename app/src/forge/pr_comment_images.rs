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
    /// The whole image changed: `boxed` is the before and after side by side ([`super::comment_whole`]).
    pub whole: bool,
    /// The rows of a page too tall to show whole that its boxed image shows ([`visualci_report::images::Images::rows`]).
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
    // A page whose size changed is made again from version 2's: its boxes now follow the size-change rule
    let current = |k: &Kept| k.version >= KEPT_VERSION || (k.version == 2 && !diff.size_changed);
    if let Some(Kept { shas, moved, rows, whole, .. }) = made.filter(current) {
        // None to make: its overlay doesn't decode, or is too big and won't stream (its blobs never change)
        if shas.is_empty() {
            return Ok(PageImages::default());
        }
        let shown = links(store, &shas, Shown { moved, rows, whole }).await?;
        if shown.boxed.is_some() {
            return Ok(shown);
        }
    }
    let (shas, shown, complete) = match make_images(store, page, &diff).await {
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
        let Shown { moved, rows, whole } = shown;
        let kept =
            serde_json::json!({ "shas": shas, "moved": moved, "rows": rows, "whole": whole, "version": KEPT_VERSION });
        if let Err(e) = db::query!("UPDATE diffs SET comment_images = {kept} WHERE id = {diff_id}").update().await {
            tracing::warn!(diff_id, error = %e, "couldn't keep a comment's images");
        }
    }
    links(store, &shas, shown).await
}

/// How a page's images show it: [`PageImages`]' `moved`, `rows` and `whole`.
#[derive(Clone, Copy)]
struct Shown {
    moved: bool,
    rows: Option<[u32; 3]>,
    whole: bool,
}

/// `diffs.comment_images`.
#[derive(serde::Deserialize)]
struct Kept {
    shas: Vec<String>,
    moved: bool,
    #[serde(default)]
    rows: Option<[u32; 3]>,
    #[serde(default)]
    whole: bool,
    /// The [`KEPT_VERSION`] that made them (0 before there was one).
    #[serde(default)]
    version: u32,
}

/// Raised when [`visualci_report::images::render`] makes images that an earlier version's don't match, so they're made
/// again: 1 when a page too big to decode whole got its window and the rows a window shows were kept (sc-10986), 2 when
/// a change to the whole image showed its before and after side by side (sc-11293), 3 when a page whose size changed
/// drew its regions by the size-change rule ([`crate::domain::diffs::shown`]; only those are made again from 2's).
const KEPT_VERSION: u32 = 3;

async fn links(store: &BlobStore, shas: &[String], shown: Shown) -> laravel::Result<PageImages> {
    let boxed = embed(store, shas.first()).await?;
    let closeup = match (embed(store, shas.get(1)).await?, embed(store, shas.get(2)).await?) {
        (Some(before), Some(after)) => Some((before, after)),
        _ => None,
    };
    let Shown { moved, rows, whole } = shown;
    Ok(PageImages { boxed, closeup, moved, whole, rows })
}

/// Render and store a changed page's comment images: their SHA-256s (the boxed page, then the before and after
/// close-ups when there are any), how they show it (content that moved, the rows a tall page's image shows, or the
/// whole image changed, [`super::comment_whole`]), and whether every
/// source image was there (the overlay, and the before and after the page has). `None` when the diff's result or every
/// image is gone; no SHA-256s when the page can't have any ([`visualci_report::images::render`]).
async fn make_images(
    store: &BlobStore,
    page: &SnapshotPage,
    diff: &crate::models::Diff,
) -> laravel::Result<Option<(Vec<String>, Shown, bool)>> {
    // The regions as every surface shows them, whatever version of the diff stored them
    let Some(result) =
        crate::domain::diffs::shown_for(diff, page.base_image.as_deref(), page.head_image.as_deref()).await?
    else {
        return Ok(None);
    };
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
        // A change to the whole image shows its before and after side by side, with no boxes or close-up (sc-11293)
        if let Some(pair) = visualci_report::whole::render(base.as_deref(), head.as_deref(), &regions) {
            return Some((pair, None, Shown { moved: false, rows: None, whole: true }));
        }
        let images = visualci_report::images::render(&shown, base.as_deref(), head.as_deref(), &regions)?;
        Some((images.boxed, images.closeup, Shown { moved: images.moved, rows: images.rows, whole: false }))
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
        return Ok(Some((Vec::new(), Shown { moved: false, rows: None, whole: false }, complete)));
    };
    let (boxed, closeup, shown) = rendered;
    let mut shas = vec![crate::domain::blobs::put(store, boxed.0, boxed.1).await?.sha256];
    if let Some((before, after)) = closeup {
        shas.push(crate::domain::blobs::put(store, before.0, before.1).await?.sha256);
        shas.push(crate::domain::blobs::put(store, after.0, after.1).await?.sha256);
    }
    Ok(Some((shas, shown, complete)))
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
