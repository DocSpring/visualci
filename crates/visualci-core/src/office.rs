//! Office documents (sc-12360): Word, Excel and PowerPoint files (DOCX, XLSX, PPTX) and their OpenDocument
//! counterparts (ODT, ODS, ODP). The renderer converts each to a PDF with a pinned LibreOffice and draws that, so
//! they're compared like any PDF, text diff included.
//!
//! All six are ZIP archives. Clients and the server tell them apart by the file's extension, with the ZIP signature
//! as a check: nothing here opens the archive on the server (customer files are parsed only on the render node). The
//! renderer and the CLI read the archive for its [`fingerprint`].

/// The Office formats VisualCI converts: extension and content type.
pub const FORMATS: [(&str, &str); 6] = [
    ("docx", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
    ("xlsx", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
    ("pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
    ("odt", "application/vnd.oasis.opendocument.text"),
    ("ods", "application/vnd.oasis.opendocument.spreadsheet"),
    ("odp", "application/vnd.oasis.opendocument.presentation"),
];

/// The start of every ZIP archive with entries: a local file header.
const ZIP_SIGNATURE: &[u8] = b"PK\x03\x04";

/// The content type of an Office file named `name` (by its extension, case ignored) whose bytes start like a ZIP
/// archive, or `None`.
#[must_use]
pub fn content_type(name: &str, bytes: &[u8]) -> Option<&'static str> {
    if !bytes.starts_with(ZIP_SIGNATURE) {
        return None;
    }
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    FORMATS.iter().find(|(e, _)| *e == ext).map(|(_, t)| *t)
}

/// Whether `content_type` is one of the Office formats ([`FORMATS`]).
#[must_use]
pub fn is_office(content_type: &str) -> bool {
    FORMATS.iter().any(|(_, t)| *t == content_type)
}

/// The extension for an Office content type ([`FORMATS`]), so a converter knows what it's reading.
#[must_use]
pub fn extension(content_type: &str) -> Option<&'static str> {
    FORMATS.iter().find(|(_, t)| *t == content_type).map(|(e, _)| *e)
}

/// Which Office format an archive's own entries say it is, for the renderer, which gets the file's bytes without its
/// name: an OpenDocument file's `mimetype` entry, or the main part an Office Open XML package must have. `None` when
/// it's neither (or not a ZIP archive).
#[cfg(feature = "office")]
#[must_use]
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    use std::io::Read;
    if !bytes.starts_with(ZIP_SIGNATURE) {
        return None;
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    if let Ok(entry) = archive.by_name("mimetype") {
        let mut mime = String::new();
        entry.take(100).read_to_string(&mut mime).ok()?;
        return FORMATS.iter().find(|(_, t)| *t == mime.trim()).map(|(_, t)| *t);
    }
    let main = [
        ("word/document.xml", FORMATS[0].1),
        ("xl/workbook.xml", FORMATS[1].1),
        ("ppt/presentation.xml", FORMATS[2].1),
    ];
    archive.by_name("[Content_Types].xml").ok()?;
    main.into_iter().find(|(part, _)| archive.index_for_name(part).is_some()).map(|(_, t)| t)
}

/// Parts left out of an Office file's [`fingerprint`]: those that change each time the file is saved (when it was
/// saved and by whom, how long it was edited, a preview of its first page) while what it draws doesn't.
#[cfg(feature = "office")]
const METADATA: [&str; 3] = ["docProps/core.xml", "docProps/app.xml", "meta.xml"];

/// The most an archive's parts may come to, uncompressed, before [`fingerprint`] gives up on reading them (an archive
/// built to expand without end). Reading that much takes a second or two; memory stays small, since each part is
/// hashed as it's read.
#[cfg(feature = "office")]
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;

/// An Office file's content fingerprint: the SHA-256 of its parts' names and contents, in name order, leaving out
/// the parts that change on every save ([`METADATA`] and `Thumbnails/`) and the values LibreOffice writes afresh in
/// others ([`office_volatile`]). A document saved again with nothing changed leaves its fingerprint as it was, so its
/// run needs no upload and no render. An archive that can't be read, or expands past [`MAX_UNPACKED`], has the SHA-256
/// of its bytes: the renderer then reports what's wrong with it.
#[cfg(feature = "office")]
#[must_use]
pub fn fingerprint(bytes: &[u8]) -> String {
    parts_fingerprint(bytes, MAX_UNPACKED).unwrap_or_else(|| crate::sha256_hex(bytes))
}

/// The fingerprint of an archive's parts, or `None` when it can't be read or its parts come to more than `limit`
/// bytes. The sizes the archive declares are checked first, so an archive built to expand is refused before a byte is
/// inflated. The zip crate stops a part that inflates past its declared size, and reading stops at `limit` whatever
/// the archive says.
#[cfg(feature = "office")]
fn parts_fingerprint(bytes: &[u8], limit: u64) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut names: Vec<String> =
        archive.file_names().map(|name| name.map(std::borrow::Cow::into_owned)).collect::<Result<_, _>>().ok()?;
    names.retain(|n| !METADATA.contains(&n.as_str()) && !n.starts_with("Thumbnails/") && !n.ends_with('/'));
    names.sort();
    let mut declared = 0u64;
    for name in &names {
        declared = declared.checked_add(archive.by_name(name).ok()?.size())?;
    }
    if declared > limit {
        return None;
    }
    let mut hash = Sha256::new();
    // Still version 1 with the blanked values (sc-12780). Blanking changes the fingerprint only of a document that held
    // one of them, whose fingerprint was never stable; every other document keeps the fingerprint its renders and
    // blobs are stored under.
    hash.update(b"visualci office 1\0");
    let mut left = limit;
    for name in names {
        let entry = archive.by_name(&name).ok()?;
        let mut blanking = office_volatile::Blanking::new(Hashing(Sha256::new(), 0));
        std::io::copy(&mut entry.take(left + 1), &mut blanking).ok()?;
        left = left.checked_sub(blanking.read)?;
        let part = blanking.finish().ok()?;
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update(part.1.to_le_bytes());
        hash.update(part.0.finalize());
    }
    Some(hex::encode(hash.finalize()))
}

/// A part's SHA-256 and length, as it's read.
#[cfg(feature = "office")]
struct Hashing(sha2::Sha256, u64);

#[cfg(feature = "office")]
impl std::io::Write for Hashing {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        sha2::Digest::update(&mut self.0, buf);
        self.1 += buf.len() as u64;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(feature = "office")]
#[path = "office_volatile.rs"]
mod office_volatile;

#[cfg(test)]
#[path = "office_tests.rs"]
mod tests;
