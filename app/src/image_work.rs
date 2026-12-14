//! One limit on the heavy image work that MCP answers and gallery thumbnails do in a process: MCP's images
//! ([`crate::mcp::images::prepare_off_thread`]), contact sheets' thumbnails and the gallery's WebP thumbnails
//! ([`crate::domain::gallery_thumbs::fetch_and_make`]). Each runs on a blocking thread. MCP's work reads a screenshot over 16
//! million pixels a row at a time (`mcp::image_rows`), so its memory goes with its output; the thumbnails decode whole
//! (up to 256 MiB for the largest), and two at once can pass a pod's memory. In production web pods do only the MCP work and
//! workers only the thumbnails, so each already queued on its own limit; one shared permit keeps a process that runs
//! both (a single-process setup, the tests) to one decode as well. Other image work (diffs, matching, pull request
//! comment images, fingerprints) isn't under it: [`visualci_core::image_hash::lock_whole_decodes`] limits their whole
//! decodes. The gallery takes the permit before its download; MCP downloads first, so a queued MCP call holds its file.

/// The permit: one of these image jobs at a time in the process.
pub static IMAGE_WORK: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// Wait for the permit. `what` names the work in the error ("scale an image").
///
/// # Errors
/// Only if the semaphore were closed, which it never is.
pub async fn permit(what: &str) -> laravel::Result<tokio::sync::SemaphorePermit<'static>> {
    IMAGE_WORK.acquire().await.map_err(|e| laravel::Error::msg(format!("waiting to {what}: {e}")))
}
