//! Whose fault a failed render was, and what its snapshot says: the PDF's own (it can't be read or drawn) or the
//! renderer's; and the warning a PDF with no pages at all has, which is neither.

use crate::models::Render;

/// What a snapshot whose render failed says: the PDF's own fault in words the person can act on ("this PDF can't be
/// read or drawn"), or the renderer's.
#[must_use]
pub fn failure_shown(render: &Render) -> String {
    let error = render.error.clone().unwrap_or_default();
    if render.fault.as_deref() == Some(INPUT_FAULT) {
        format!("this PDF can't be read or drawn, so it has no pages to compare: {error}")
    } else {
        format!("rendering failed: {error}")
    }
}

/// The warning a render of a PDF with no pages at all has: the renderer's (`visualci-renderer`'s `EMPTY_WARNING`).
/// Two such PDFs compare as the same whatever their bytes.
pub const EMPTY_WARNING: &str = "empty: this PDF has no pages.";

/// A failed render's `fault` when the renderer found the PDF itself can't be read or drawn ([`super::fail_permanently`]): the
/// input's fault, shown to the person on the snapshot and left out of the renderers' failure alert. Any other failure
/// (no `fault`) is the renderer's: a timeout, a crash, running out of memory, claims or checks that ran out.
pub const INPUT_FAULT: &str = "input";
