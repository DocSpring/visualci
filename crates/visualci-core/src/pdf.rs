//! PDF fingerprints: a hash of what a PDF draws, not of its bytes.
//!
//! Producers such as PDFBox and Chrome write a creation date, a modification date, random document IDs and sometimes
//! random font subset tags into every PDF, so two runs of the same input rarely have the same SHA-256. This
//! fingerprint ignores all of that. Per page it hashes the page boxes and rotation, the decompressed content streams,
//! every resource the page uses (fonts, images, form XObjects, patterns, graphics states), recursively and by value
//! rather than by object number, and the appearance of each visible annotation. The document fingerprint combines the
//! page fingerprints with the few document-level settings that change rendering.
//!
//! Page fingerprints are also the alignment key for multi-page diffs: an inserted page is one insertion in the
//! sequence of page fingerprints, not N changed pages.
//!
//! A fingerprint that changes when nothing visible changed only costs a render (identical renders still deduplicate
//! by image hash). A fingerprint that stays the same when the drawing changed would hide a regression, so when in
//! doubt this hashes more, not less.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Bumped whenever the algorithm changes, so old fingerprints never match new ones.
pub const ALGORITHM: &str = "vci-pdf-1";

/// How the fingerprint was computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// From the parsed PDF: what each page draws.
    Drawn,
    /// The PDF couldn't be parsed, so the fingerprint is the SHA-256 of its bytes.
    Bytes,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PdfFingerprint {
    pub algorithm: String,
    pub method: Method,
    /// The document fingerprint (hex SHA-256).
    pub document: String,
    /// SHA-256 of the file's bytes. Byte-stable producers can be matched on this alone.
    pub bytes_sha256: String,
    /// One fingerprint per page, in page order. Empty when `method` is `bytes`.
    pub pages: Vec<String>,
    /// Why the PDF couldn't be parsed, when `method` is `bytes`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Fingerprint a PDF file.
pub fn fingerprint_file(path: impl AsRef<Path>) -> std::io::Result<PdfFingerprint> {
    Ok(fingerprint_bytes(&std::fs::read(path)?))
}

/// Fingerprint a PDF from its bytes. Never fails: a PDF that can't be parsed gets a byte fingerprint.
pub fn fingerprint_bytes(bytes: &[u8]) -> PdfFingerprint {
    let bytes_sha256 = crate::sha256_hex(bytes);
    match drawn_fingerprint(bytes) {
        Ok((document, pages)) => PdfFingerprint {
            algorithm: ALGORITHM.to_string(),
            method: Method::Drawn,
            document,
            bytes_sha256,
            pages,
            error: None,
        },
        Err(error) => PdfFingerprint {
            algorithm: ALGORITHM.to_string(),
            method: Method::Bytes,
            document: crate::sha256_hex(format!("{ALGORITHM}:bytes:{bytes_sha256}").as_bytes()),
            bytes_sha256,
            pages: Vec::new(),
            error: Some(error),
        },
    }
}

fn drawn_fingerprint(bytes: &[u8]) -> Result<(String, Vec<String>), String> {
    let mut doc = Document::load_mem(bytes).map_err(|e| e.to_string())?;
    if doc.is_encrypted() {
        // Most encrypted PDFs in the wild have an empty user password (permissions only).
        doc.decrypt("").map_err(|e| format!("encrypted: {e}"))?;
    }
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if page_ids.is_empty() {
        return Err("no pages".to_string());
    }
    let mut hasher = Hasher::new(&doc);
    let pages: Vec<String> = page_ids.iter().map(|id| hex::encode(hasher.page(*id))).collect();

    let mut h = Sha256::new();
    h.update(ALGORITHM.as_bytes());
    h.update(b":document");
    put_len(&mut h, pages.len());
    for page in &pages {
        h.update(page.as_bytes());
    }
    h.update(hasher.document_settings());
    Ok((hex::encode(h.finalize()), pages))
}

/// Dictionary keys that never change what is drawn, but do change from run to run (dates, IDs, producer strings) or
/// point back up the object tree (which would make every page hash the whole document).
const SKIPPED_KEYS: &[&[u8]] = &[
    b"Parent",
    b"P",
    b"Metadata",
    b"StructParent",
    b"StructParents",
    b"StructTreeRoot",
    b"ID",
    b"CreationDate",
    b"ModDate",
    b"Producer",
    b"Creator",
    b"M",
    b"NM",
    b"LastModified",
    b"PieceInfo",
    b"Length",
    b"DL",
];

/// Keys inherited from the page tree (PDF 32000-1, 7.7.3.4).
const INHERITED_KEYS: &[&[u8]] = &[b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// Annotation flags (PDF 32000-1, 12.5.3).
const ANNOT_HIDDEN: i64 = 1 << 1;
const ANNOT_NO_VIEW: i64 = 1 << 5;

struct Hasher<'a> {
    doc: &'a Document,
    memo: HashMap<ObjectId, [u8; 32]>,
    in_progress: HashSet<ObjectId>,
}

impl<'a> Hasher<'a> {
    fn new(doc: &'a Document) -> Self {
        Self { doc, memo: HashMap::new(), in_progress: HashSet::new() }
    }

    fn page(&mut self, page_id: ObjectId) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(ALGORITHM.as_bytes());
        h.update(b":page");
        let Ok(page) = self.doc.get_dictionary(page_id) else {
            h.update(b"missing page");
            return h.finalize().into();
        };

        let media_box = self.inherited(page, b"MediaBox");
        let crop_box = self.inherited(page, b"CropBox").or_else(|| media_box.clone());
        for (key, value) in [
            (&b"MediaBox"[..], media_box),
            (b"CropBox", crop_box),
            (b"Rotate", self.inherited(page, b"Rotate")),
            (b"Resources", self.inherited(page, b"Resources")),
            (b"UserUnit", page.get(b"UserUnit").ok().cloned()),
            (b"Group", page.get(b"Group").ok().cloned()),
        ] {
            put_name(&mut h, key);
            match value {
                Some(value) => self.feed(&mut h, &value),
                None => h.update(b"-"),
            }
        }

        put_name(&mut h, b"Contents");
        let contents = self.contents(page);
        put_bytes(&mut h, &contents);

        put_name(&mut h, b"Annots");
        if let Ok(annots) = page.get(b"Annots") {
            let annots = self.resolve(annots).cloned();
            if let Some(Object::Array(annots)) = annots {
                for annot in &annots {
                    if let Some(Object::Dictionary(annot)) = self.resolve(annot).cloned() {
                        self.annotation(&mut h, &annot);
                    }
                }
            }
        }
        h.finalize().into()
    }

    /// The document-level settings that change how pages render: optional content defaults and whether form fields
    /// regenerate their appearances.
    fn document_settings(&mut self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"settings");
        let catalog = self.doc.catalog().ok().cloned();
        if let Some(catalog) = catalog {
            if let Some(oc) = catalog.get(b"OCProperties").ok().cloned() {
                put_name(&mut h, b"OCProperties");
                self.feed(&mut h, &oc);
            }
            let acroform = catalog.get(b"AcroForm").ok().and_then(|o| self.resolve(o)).cloned();
            if let Some(Object::Dictionary(acroform)) = acroform
                && let Ok(Object::Boolean(true)) = acroform.get(b"NeedAppearances")
            {
                put_name(&mut h, b"NeedAppearances");
            }
        }
        h.finalize().into()
    }

    /// A visible annotation: its type, place, flags and normal appearance. Without an appearance stream, a viewer
    /// draws the annotation from its other entries (a form field's value and default appearance), so those are hashed
    /// instead.
    fn annotation(&mut self, h: &mut Sha256, annot: &Dictionary) {
        let flags = match annot.get(b"F") {
            Ok(Object::Integer(f)) => *f,
            _ => 0,
        };
        if flags & (ANNOT_HIDDEN | ANNOT_NO_VIEW) != 0 {
            return;
        }
        let subtype = annot.get(b"Subtype").ok().and_then(|o| o.as_name().ok()).unwrap_or(b"");
        if subtype == b"Popup" {
            return;
        }
        h.update(b"annot");
        put_name(h, subtype);
        for key in [&b"Rect"[..], b"F", b"AS"] {
            if let Ok(value) = annot.get(key) {
                put_name(h, key);
                let value = value.clone();
                self.feed(h, &value);
            }
        }
        let normal = annot
            .get(b"AP")
            .ok()
            .and_then(|ap| self.resolve(ap))
            .and_then(|ap| ap.as_dict().ok())
            .and_then(|ap| ap.get(b"N").ok())
            .cloned();
        match normal.as_ref().and_then(|n| self.resolve(n)).cloned() {
            Some(Object::Stream(stream)) => {
                put_name(h, b"N");
                self.feed_stream(h, &stream);
            }
            // A dictionary of appearance states (a checkbox): the one named by /AS is drawn.
            Some(Object::Dictionary(states)) => {
                let state = annot.get(b"AS").ok().and_then(|o| o.as_name().ok()).unwrap_or(b"Off");
                put_name(h, b"N");
                match states.get(state).ok().cloned() {
                    Some(appearance) => self.feed(h, &appearance),
                    None => h.update(b"-"),
                }
            }
            _ => {
                h.update(b"no-appearance");
                let annot = annot.clone();
                self.feed_dict(h, &annot, &[]);
            }
        }
    }

    /// The page's content streams, decompressed and joined.
    fn contents(&mut self, page: &Dictionary) -> Vec<u8> {
        let Ok(contents) = page.get(b"Contents") else {
            return Vec::new();
        };
        let streams: Vec<Object> = match self.resolve(contents).cloned() {
            Some(Object::Array(parts)) => parts,
            Some(other) => vec![other],
            None => Vec::new(),
        };
        let mut out = Vec::new();
        for part in &streams {
            if let Some(Object::Stream(stream)) = self.resolve(part).cloned() {
                out.extend_from_slice(&stream_data(&stream).0);
                out.push(b'\n');
            }
        }
        out
    }

    fn inherited(&self, page: &Dictionary, key: &[u8]) -> Option<Object> {
        debug_assert!(INHERITED_KEYS.contains(&key) || key == b"MediaBox");
        let mut dict = page.clone();
        for _ in 0..64 {
            if let Ok(value) = dict.get(key) {
                return Some(value.clone());
            }
            let parent = dict.get(b"Parent").ok()?.as_reference().ok()?;
            dict = self.doc.get_dictionary(parent).ok()?.clone();
        }
        None
    }

    fn resolve<'o>(&'o self, object: &'o Object) -> Option<&'o Object> {
        let mut object = object;
        for _ in 0..32 {
            match object {
                Object::Reference(id) => object = self.doc.get_object(*id).ok()?,
                other => return Some(other),
            }
        }
        None
    }

    fn feed(&mut self, h: &mut Sha256, object: &Object) {
        match object {
            Object::Null => h.update(b"n"),
            Object::Boolean(b) => h.update(if *b { b"T" } else { b"F" }),
            Object::Integer(i) => put_number(h, *i as f64),
            Object::Real(r) => put_number(h, f64::from(*r)),
            Object::Name(name) => put_name(h, name),
            Object::String(s, _) => {
                h.update(b"s");
                put_bytes(h, s);
            }
            Object::Array(items) => {
                h.update(b"[");
                put_len(h, items.len());
                for item in items {
                    self.feed(h, item);
                }
            }
            Object::Dictionary(dict) => self.feed_dict(h, dict, &[]),
            Object::Stream(stream) => self.feed_stream(h, stream),
            Object::Reference(id) => {
                let digest = self.reference(*id);
                h.update(b"R");
                h.update(digest);
            }
        }
    }

    /// Objects are hashed by value: two copies of the same font under different object numbers hash the same.
    fn reference(&mut self, id: ObjectId) -> [u8; 32] {
        if let Some(digest) = self.memo.get(&id) {
            return *digest;
        }
        if !self.in_progress.insert(id) {
            return Sha256::digest(b"cycle").into();
        }
        let digest: [u8; 32] = match self.doc.get_object(id) {
            Ok(object) => {
                let object = object.clone();
                let mut h = Sha256::new();
                self.feed(&mut h, &object);
                h.finalize().into()
            }
            Err(_) => Sha256::digest(b"missing").into(),
        };
        self.in_progress.remove(&id);
        self.memo.insert(id, digest);
        digest
    }

    fn feed_dict(&mut self, h: &mut Sha256, dict: &Dictionary, extra_skipped: &[&[u8]]) {
        let mut entries: Vec<(&Vec<u8>, &Object)> = dict
            .iter()
            .filter(|(key, _)| !SKIPPED_KEYS.contains(&key.as_slice()) && !extra_skipped.contains(&key.as_slice()))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(b.0));
        h.update(b"<<");
        put_len(h, entries.len());
        for (key, value) in entries {
            put_name(h, key);
            self.feed(h, value);
        }
    }

    fn feed_stream(&mut self, h: &mut Sha256, stream: &Stream) {
        let (data, decoded) = stream_data(stream);
        h.update(b"stream");
        let skipped: &[&[u8]] = if decoded { &[b"Filter", b"DecodeParms"] } else { &[] };
        self.feed_dict(h, &stream.dict, skipped);
        put_bytes(h, &data);
    }
}

/// A stream's data, decompressed when its filters are ones we can undo (Flate, LZW, ASCII85...). Image codecs
/// (DCT, JPX, JBIG2, CCITT) stay encoded: their bytes are already deterministic. The flag says whether the data was
/// decoded, in which case the filter entries no longer describe it.
fn stream_data(stream: &Stream) -> (Vec<u8>, bool) {
    if stream.dict.get(b"Filter").is_err() {
        return (stream.content.clone(), true);
    }
    match stream.decompressed_content() {
        Ok(data) => (data, true),
        Err(_) => (stream.content.clone(), false),
    }
}

fn put_len(h: &mut Sha256, len: usize) {
    h.update((len as u64).to_le_bytes());
}

fn put_bytes(h: &mut Sha256, bytes: &[u8]) {
    put_len(h, bytes.len());
    h.update(bytes);
}

/// Names, with font subset tags removed: `ABCDEF+Helvetica` and `GHIJKL+Helvetica` are the same font, and some
/// producers pick the tag at random.
fn put_name(h: &mut Sha256, name: &[u8]) {
    h.update(b"/");
    put_bytes(h, strip_subset_tag(name));
}

fn strip_subset_tag(name: &[u8]) -> &[u8] {
    if name.len() > 7 && name[6] == b'+' && name[..6].iter().all(u8::is_ascii_uppercase) { &name[7..] } else { name }
}

/// Numbers by value: `1`, `1.0` and `1.00001` (float noise) hash the same.
fn put_number(h: &mut Sha256, n: f64) {
    let rounded = (n * 10_000.0).round() / 10_000.0;
    h.update(b"#");
    h.update(format!("{rounded}").as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::content::{Content, Operation};
    use lopdf::dictionary;

    /// A one-page PDF that draws `text`, with the given document ID and creation date.
    fn sample_pdf(text: &str, id: &str, date: &str, subset_tag: &str) -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => Object::Name(format!("{subset_tag}+Helvetica").into_bytes()),
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 24.into()]),
                Operation::new("Td", vec![100.into(), 600.into()]),
                Operation::new("Tj", vec![Object::string_literal(text)]),
                Operation::new("ET", vec![]),
            ],
        };
        let mut stream = Stream::new(dictionary! {}, content.encode().unwrap());
        stream.compress().unwrap();
        let content_id = doc.add_object(stream);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![page_id.into()],
                "Count" => 1,
                "Resources" => resources_id,
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        let info_id = doc.add_object(dictionary! {
            "Producer" => Object::string_literal("test"),
            "CreationDate" => Object::string_literal(date),
        });
        doc.trailer.set("Root", catalog_id);
        doc.trailer.set("Info", info_id);
        doc.trailer.set("ID", Object::Array(vec![Object::string_literal(id), Object::string_literal(id)]));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn ignores_dates_ids_and_subset_tags() {
        let a = fingerprint_bytes(&sample_pdf("Hello", "AAAA", "D:20260101000000Z", "ABCDEF"));
        let b = fingerprint_bytes(&sample_pdf("Hello", "BBBB", "D:20261126120000Z", "QWERTY"));
        assert_eq!(a.method, Method::Drawn);
        assert_ne!(a.bytes_sha256, b.bytes_sha256);
        assert_eq!(a.document, b.document);
        assert_eq!(a.pages, b.pages);
    }

    #[test]
    fn changes_when_the_drawing_changes() {
        let a = fingerprint_bytes(&sample_pdf("Hello", "AAAA", "D:20260101000000Z", "ABCDEF"));
        let b = fingerprint_bytes(&sample_pdf("Hellp", "AAAA", "D:20260101000000Z", "ABCDEF"));
        assert_ne!(a.document, b.document);
        assert_ne!(a.pages, b.pages);
    }

    #[test]
    fn falls_back_to_bytes_for_unparseable_input() {
        let f = fingerprint_bytes(b"not a pdf");
        assert_eq!(f.method, Method::Bytes);
        assert!(f.pages.is_empty());
        assert!(f.error.is_some());
    }

    #[test]
    fn subset_tags() {
        assert_eq!(strip_subset_tag(b"ABCDEF+Helvetica"), b"Helvetica");
        assert_eq!(strip_subset_tag(b"Helvetica"), b"Helvetica");
        assert_eq!(strip_subset_tag(b"abcdef+Helvetica"), b"abcdef+Helvetica");
    }
}
