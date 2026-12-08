//! Each page's text with its position, for masks drawn from text (sc-10701): drawn only for a render that asks for it
//! (its renderer key has `+text`), in a pass of its own with its own time and memory limits. Like the text, it's a
//! help: a failure leaves the pages without layouts and says so in a warning, and the render goes on.

use std::path::Path;
use std::time::Duration;

use visualci_core::pdf_text::{Layout, MAX_LAYOUT_BYTES, from_stext};

/// How long reading the layout may take.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// The most memory MuPDF may take reading it, in bytes.
pub const MEMORY: u64 = 1 << 30;
/// The largest file MuPDF may write for one page, in bytes: a page of a million tiny glyphs can't fill the disk.
pub const FILE_SIZE: u64 = 64 << 20;
/// The largest page file read, in bytes: a bigger one would make a layout past `MAX_LAYOUT_BYTES` anyway.
const READ_LIMIT: u64 = 16 << 20;
/// The warning when the layout couldn't be read: text-matched masks then don't apply to this document.
pub const WARNING: &str = "no text positions, so pdf_text_patterns masked nothing";

/// Each page's layout as JSON (`""` for a page without one), and a warning when any page has none because reading
/// failed, took longer than [`TIMEOUT`] or was larger than [`MAX_LAYOUT_BYTES`]. Nothing unless `on` (the job asked).
pub async fn extract(pdf: &Path, dir: &Path, pages: usize, dpi: u32, on: bool) -> (Vec<String>, Option<String>) {
    if !on {
        return (Vec::new(), None);
    }
    extract_within(pdf, dir, pages, dpi, TIMEOUT).await
}

async fn extract_within(
    pdf: &Path,
    dir: &Path,
    pages: usize,
    dpi: u32,
    limit: Duration,
) -> (Vec<String>, Option<String>) {
    let none = || (vec![String::new(); pages], Some(WARNING.to_string()));
    let out = dir.join("layout");
    if tokio::fs::create_dir_all(&out).await.is_err() {
        return none();
    }
    // prlimit caps MuPDF's address space: a page that would take more fails on its own, not the renderer.
    let status = crate::engine("prlimit")
        .arg(format!("--as={MEMORY}"))
        .arg(format!("--fsize={FILE_SIZE}"))
        .args(["--", "mutool", "draw", "-q", "-F", "stext", "-o"])
        .arg(out.join("page-%d.xml"))
        .arg(pdf)
        .kill_on_drop(true)
        .status();
    match tokio::time::timeout(limit, status).await {
        Ok(Ok(s)) if s.success() => {}
        Ok(_) => return none(),
        Err(_) => {
            return (
                vec![String::new(); pages],
                Some(format!("{WARNING}: reading them took over {} s", limit.as_secs())),
            );
        }
    }
    let scale = f64::from(dpi) / 72.0;
    let mut warning = None;
    let layouts = (1..=pages)
        .map(|n| {
            let path = out.join(format!("page-{n}.xml"));
            if std::fs::metadata(&path).is_ok_and(|m| m.len() > READ_LIMIT) {
                warning = Some(format!("{WARNING} on page {n}: its text is too long"));
                return String::new();
            }
            let Ok(xml) = std::fs::read_to_string(path) else {
                warning = Some(WARNING.to_string());
                return String::new();
            };
            let json = serde_json::to_string(&from_stext(&xml, scale)).unwrap_or_default();
            if json.len() > MAX_LAYOUT_BYTES {
                warning = Some(format!("{WARNING} on page {n}: its text is too long"));
                return String::new();
            }
            if json == serde_json::to_string(&Layout::default()).unwrap_or_default() { String::new() } else { json }
        })
        .collect();
    (layouts, warning)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_pdf_mupdf_cant_read_gives_no_layouts_and_a_warning() {
        let dir = tempfile::tempdir().expect("dir");
        let pdf = dir.path().join("x.pdf");
        std::fs::write(&pdf, b"not a pdf").expect("write");
        let (layouts, warning) = extract(&pdf, dir.path(), 2, 144, true).await;
        assert_eq!(layouts, ["", ""]);
        assert!(warning.is_some_and(|w| w.starts_with(WARNING)));
        // A job that didn't ask for layouts reads nothing, so nothing can fail.
        assert_eq!(extract(&pdf, dir.path(), 2, 144, false).await, (Vec::new(), None));
    }
}
