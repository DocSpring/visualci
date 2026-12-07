//! Encrypted PDFs an engine can't open without a password it doesn't have (a user password, or certificate
//! encryption): not a failure, but a render with no pages and a warning, which the server compares by the file
//! (sc-10424).

/// The warning an encrypted PDF the engine can't open is reported with, when its fingerprint is its bytes (its
/// structure couldn't be read either). The server recognizes such a PDF by `"encrypted": true` in the report, never by
/// this text.
pub const ENCRYPTED_WARNING: &str = "encrypted: VisualCI can't open this PDF without its password, so it has no pages to \
                                 show. It's compared by its file: unchanged only when the bytes are the same.";

/// The same, when its fingerprint is its structure (`visualci_core::pdf::Method::Structure`, sc-10569). The app shows
/// the blind spot (an edit that keeps every encrypted length the same) in a tooltip, by "compared by its structure".
pub const ENCRYPTED_STRUCTURE_WARNING: &str = "encrypted: VisualCI can't open this PDF without its password, so it has \
                                 no pages to show. It's compared by its structure.";

/// The warning an encrypted PDF is reported with, and its structure when that's what its fingerprint is made of: the
/// server tells a reviewer what changed from it (page sizes, encrypted lengths).
pub fn reported(method: visualci_core::pdf::Method, bytes: &[u8]) -> (String, Option<visualci_core::pdf::Structure>) {
    match method {
        visualci_core::pdf::Method::Structure => {
            (ENCRYPTED_STRUCTURE_WARNING.to_string(), visualci_core::pdf::structure(bytes))
        }
        _ => (ENCRYPTED_WARNING.to_string(), None),
    }
}

/// The engine refused the PDF as encrypted with a password it doesn't have, or a certificate.
#[derive(Debug)]
pub struct Encrypted(pub String);

impl std::fmt::Display for Encrypted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Encrypted {}

/// Exit code of VisualCI's PDFBox rasterizer (docker/renderer/VisualciRender.java) for an encrypted PDF it can't open:
/// a user password, or certificate encryption.
const PDFBOX_ENCRYPTED: i32 = 6;

/// Whether an engine's failure is an encrypted PDF it can't open without a password: the rasterizer's own exit code,
/// or MuPDF's errors for a wrong password and for certificate encryption, which it doesn't support.
pub fn failure_is_encrypted(engine_name: &str, code: Option<i32>, stderr: &str) -> bool {
    match (engine_name, code) {
        ("pdfbox", Some(code)) => code == PDFBOX_ENCRYPTED,
        ("mutool", Some(1)) => {
            let stderr = stderr.to_lowercase();
            stderr.contains("cannot authenticate password") || stderr.contains("adobe.pubsec")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_pdfs_are_told_apart_from_unreadable_ones() {
        assert!(failure_is_encrypted("pdfbox", Some(6), "visualci-error: encrypted: InvalidPasswordException"));
        assert!(!failure_is_encrypted("pdfbox", Some(4), "visualci-error: End-of-File, expected line"));
        assert!(
            !super::super::failure_is_permanent("pdfbox", Some(6), ""),
            "never a failure: it's reported with no pages"
        );
        assert!(failure_is_encrypted("mutool", Some(1), "error: cannot authenticate password: source.pdf"));
        assert!(failure_is_encrypted("mutool", Some(1), "error: unknown encryption handler: 'Adobe.PubSec'"));
        assert!(!failure_is_encrypted("mutool", Some(1), "error: cannot recognize xref format"));
        assert!(!failure_is_encrypted("mutool", None, "cannot authenticate password"));
    }
}
