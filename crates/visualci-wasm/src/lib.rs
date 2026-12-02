//! VisualCI's PDF comparison in the browser, for visualci.com's "Compare two PDFs" page: the same fingerprints, page
//! alignment, image diff and text diff the server uses, built for `wasm32-unknown-unknown`.
//!
//! The interface is plain C, with no wasm-bindgen, so the build needs only the Rust target. JavaScript allocates
//! input with [`alloc`], writes bytes into the module's memory, calls a function, and reads its JSON answer at
//! [`result_ptr`] for [`result_len`] bytes (and an image diff's overlay, RGBA, at [`overlay_ptr`]). Each call replaces
//! the previous answer. The page is server-free: nothing leaves the browser.
#![allow(unsafe_code)]

use std::cell::RefCell;

use image::RgbaImage;
use serde::Deserialize;
use visualci_core::{align, diff, pdf, text};

thread_local! {
    static RESULT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static OVERLAY: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn answer(value: &serde_json::Value) -> usize {
    let bytes = serde_json::to_vec(value).unwrap_or_else(|e| format!("{{\"error\":{:?}}}", e.to_string()).into_bytes());
    let len = bytes.len();
    RESULT.with(|r| *r.borrow_mut() = bytes);
    len
}

/// # Safety
/// `ptr` and `len` must describe memory the caller wrote, from [`alloc`].
unsafe fn input<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 { &[] } else { unsafe { std::slice::from_raw_parts(ptr, len) } }
}

fn json_input<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, usize> {
    serde_json::from_slice(bytes).map_err(|e| answer(&serde_json::json!({ "error": e.to_string() })))
}

/// Room for `len` bytes of input. Free it with [`dealloc`].
#[unsafe(no_mangle)]
pub extern "C" fn alloc(len: usize) -> *mut u8 {
    let mut buffer = Vec::<u8>::with_capacity(len);
    let ptr = buffer.as_mut_ptr();
    std::mem::forget(buffer);
    ptr
}

/// Free what [`alloc`] gave.
///
/// # Safety
/// `ptr` and `len` must be exactly what [`alloc`] was given and returned, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dealloc(ptr: *mut u8, len: usize) {
    drop(unsafe { Vec::from_raw_parts(ptr, 0, len) });
}

/// Where the last answer (JSON) is.
#[unsafe(no_mangle)]
pub extern "C" fn result_ptr() -> *const u8 {
    RESULT.with(|r| r.borrow().as_ptr())
}

/// How long the last answer is.
#[unsafe(no_mangle)]
pub extern "C" fn result_len() -> usize {
    RESULT.with(|r| r.borrow().len())
}

/// Where the last image diff's overlay is: RGBA, the size its answer gives.
#[unsafe(no_mangle)]
pub extern "C" fn overlay_ptr() -> *const u8 {
    OVERLAY.with(|o| o.borrow().as_ptr())
}

/// How long the last overlay is.
#[unsafe(no_mangle)]
pub extern "C" fn overlay_len() -> usize {
    OVERLAY.with(|o| o.borrow().len())
}

/// A PDF's fingerprint: the document's and each page's, as the server computes them. Answers `PdfFingerprint`.
///
/// # Safety
/// The input is a PDF's bytes, written at `ptr`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pdf_fingerprint(ptr: *const u8, len: usize) -> usize {
    let bytes = unsafe { input(ptr, len) };
    answer(&serde_json::to_value(pdf::fingerprint_bytes(bytes)).unwrap_or_default())
}

#[derive(Deserialize)]
struct AlignInput {
    base: Vec<String>,
    head: Vec<String>,
    base_text: Option<Vec<String>>,
    head_text: Option<Vec<String>>,
}

/// Line up two documents' pages from their page fingerprints and, when given, each page's text: input
/// `{base, head, base_text?, head_text?}`, answer a list of `PageOp`s (unchanged, changed, inserted, removed).
///
/// # Safety
/// The input is that JSON, written at `ptr`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn align_pages(ptr: *const u8, len: usize) -> usize {
    let a: AlignInput = match json_input(unsafe { input(ptr, len) }) {
        Ok(a) => a,
        Err(n) => return n,
    };
    let ops = align::align_pages(&a.base, &a.head, a.base_text.as_deref(), a.head_text.as_deref());
    answer(&serde_json::to_value(ops).unwrap_or_default())
}

/// Compare two pages rendered as RGBA, exactly (`threshold` 0) as the server does for documents, or perceptually.
/// Answers the `DiffResult`; the overlay (the head faded, changed pixels red) is at [`overlay_ptr`], `width` by
/// `height` from the answer.
///
/// # Safety
/// `base` and `head` must hold `width * height * 4` bytes each, written by the caller.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn image_diff(
    base: *const u8,
    base_width: u32,
    base_height: u32,
    head: *const u8,
    head_width: u32,
    head_height: u32,
    threshold: f64,
    ignore_anti_aliasing: u32,
) -> usize {
    let image = |ptr: *const u8, w: u32, h: u32| {
        let bytes = unsafe { input(ptr, (w as usize) * (h as usize) * 4) };
        RgbaImage::from_raw(w, h, bytes.to_vec())
    };
    let (Some(base), Some(head)) = (image(base, base_width, base_height), image(head, head_width, head_height)) else {
        return answer(&serde_json::json!({ "error": "an image's size doesn't match its bytes" }));
    };
    let options = diff::DiffOptions { threshold, ignore_anti_aliasing: ignore_anti_aliasing != 0 };
    let (result, overlay) = diff::diff(&base, &head, options);
    OVERLAY.with(|o| *o.borrow_mut() = overlay.into_raw());
    answer(&serde_json::to_value(result).unwrap_or_default())
}

#[derive(Deserialize)]
struct TextInput {
    base: String,
    head: String,
}

/// A line diff of one page's text, three lines of context around each change: input `{base, head}`, answer a list of
/// `LineChange`s.
///
/// # Safety
/// The input is that JSON, written at `ptr`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn text_diff(ptr: *const u8, len: usize) -> usize {
    let t: TextInput = match json_input(unsafe { input(ptr, len) }) {
        Ok(t) => t,
        Err(n) => return n,
    };
    answer(&serde_json::to_value(text::page_diff(&t.base, &t.head, 3)).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read() -> serde_json::Value {
        let bytes = unsafe { std::slice::from_raw_parts(result_ptr(), result_len()) };
        serde_json::from_slice(bytes).unwrap()
    }

    fn write(bytes: &[u8]) -> (*mut u8, usize) {
        let ptr = alloc(bytes.len());
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
        (ptr, bytes.len())
    }

    #[test]
    fn diffs_two_images_through_the_c_interface() {
        let base = vec![255u8; 4 * 4 * 4];
        let mut head = base.clone();
        head[0] = 0;
        let (b, bl) = write(&base);
        let (h, hl) = write(&head);
        unsafe { image_diff(b, 4, 4, h, 4, 4, 0.0, 0) };
        let r = read();
        assert_eq!(r["changed_pixels"], 1);
        assert_eq!(overlay_len(), 64);
        unsafe { dealloc(b, bl) };
        unsafe { dealloc(h, hl) };
    }

    #[test]
    fn aligns_pages_and_diffs_text() {
        let (p, l) = write(br#"{"base":["a","b"],"head":["a","x","b"]}"#);
        unsafe { align_pages(p, l) };
        let ops = read();
        assert_eq!(ops.as_array().unwrap().len(), 3, "{ops}");
        unsafe { dealloc(p, l) };
        let (p, l) = write(br#"{"base":"one\ntwo","head":"one\nthree"}"#);
        unsafe { text_diff(p, l) };
        assert!(read().as_array().unwrap().iter().any(|c| c["tag"] == "+" && c["text"] == "three"));
        unsafe { dealloc(p, l) };
        let (p, l) = write(b"not a pdf");
        unsafe { pdf_fingerprint(p, l) };
        assert_eq!(read()["method"], "bytes");
        unsafe { dealloc(p, l) };
    }
}
