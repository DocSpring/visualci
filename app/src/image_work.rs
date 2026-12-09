//! One limit on heavy image work per process, whichever part of the app asks: MCP answers' images, contact sheets'
//! thumbnails and the gallery's WebP thumbnails. Each decodes a whole screenshot on a blocking thread (up to 256 MiB for
//! the largest), and a web process serves both the gallery and MCP: two such decodes at once pass a web pod's memory
//! (the OOM of 9 Dec 2026, gallery thumbnails then an MCP diff). A caller takes the permit before its download and
//! keeps it until its pixels are encoded; the rest wait their turn.

/// The permit: one image job at a time in the process.
pub static IMAGE_WORK: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// Wait for the permit. `what` names the work in the error ("scale an image").
///
/// # Errors
/// Only if the semaphore were closed, which it never is.
pub async fn permit(what: &str) -> laravel::Result<tokio::sync::SemaphorePermit<'static>> {
    IMAGE_WORK.acquire().await.map_err(|e| laravel::Error::msg(format!("waiting to {what}: {e}")))
}
