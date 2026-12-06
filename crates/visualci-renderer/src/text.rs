//! Each page's text, via mutool, for reviewers and page alignment. Text is a help, so a failure gives empty text.

use std::path::Path;
use std::time::Duration;

/// How long extracting the text may take. MuPDF walks every form XObject draw, so a page whose forms are shared across
/// levels of nesting takes minutes (OpenPDF's nested form XObject stress test: 160 s for one page), past the render's
/// whole timeout. Ordinary documents take well under a second (sc-10424).
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Each page's text, and a warning when extracting it took longer than [`TIMEOUT`] (the pages then have none).
pub async fn extract(pdf: &Path, dir: &Path, pages: usize) -> (Vec<String>, Option<String>) {
    extract_within(pdf, dir, pages, TIMEOUT).await
}

async fn extract_within(pdf: &Path, dir: &Path, pages: usize, limit: Duration) -> (Vec<String>, Option<String>) {
    let none = vec![String::new(); pages];
    let out = dir.join("text");
    if tokio::fs::create_dir_all(&out).await.is_err() {
        return (none, None);
    }
    let status = crate::engine("mutool")
        .args(["draw", "-q", "-F", "txt", "-o"])
        .arg(out.join("page-%d.txt"))
        .arg(pdf)
        .kill_on_drop(true)
        .status();
    let status = match tokio::time::timeout(limit, status).await {
        Ok(status) => status,
        Err(_) => {
            let warning = format!("no page text: extracting it took over {} s", limit.as_secs());
            return (none, Some(warning));
        }
    };
    if !matches!(status, Ok(s) if s.success()) {
        return (none, None);
    }
    let texts = (1..=pages)
        .map(|n| std::fs::read_to_string(out.join(format!("page-{n}.txt"))).unwrap_or_default().trim_end().to_string())
        .collect();
    (texts, None)
}
