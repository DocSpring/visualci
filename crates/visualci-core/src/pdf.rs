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
//! Embedded TrueType and OpenType font programs (`FontFile2`, `FontFile3`) are hashed with the times and checksums
//! in their `head` table zeroed: fontTools, which WeasyPrint, fpdf2 and others use to subset fonts, stamps the time
//! it saves each subset into `head.modified`, and that changes two checksums with it (sc-9164).
//!
//! A fingerprint that changes when nothing visible changed only costs a render (identical renders still deduplicate
//! by image hash). A fingerprint that stays the same when the drawing changed would hide a regression, so when in
//! doubt this hashes more, not less.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Bumped whenever a change could let two PDFs that draw differently share a fingerprint, so fingerprints from
/// before it never match ones from after. A change that only makes fewer things count (sc-9164's font timestamps)
/// keeps it: an old fingerprint can then only equal a new one for PDFs that draw the same, and only PDFs the change
/// touches get new fingerprints.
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

/// The document fingerprint with every embedded font program left out (their dictionaries, names and widths still
/// count): equal for two PDFs whose drawing is the same and whose embedded fonts differ, which `compare-runs` reports
/// as fonts that differ only in their data. `None` when the PDF can't be parsed.
pub fn fingerprint_without_font_programs(bytes: &[u8]) -> Option<String> {
    drawn_fingerprint_with(bytes, FontPrograms::Omitted).ok().map(|(document, _)| document)
}

fn drawn_fingerprint(bytes: &[u8]) -> Result<(String, Vec<String>), String> {
    drawn_fingerprint_with(bytes, FontPrograms::Normalized)
}

fn drawn_fingerprint_with(bytes: &[u8], fonts: FontPrograms) -> Result<(String, Vec<String>), String> {
    let mut doc = Document::load_mem(bytes).map_err(|e| e.to_string())?;
    if doc.is_encrypted() {
        // Most encrypted PDFs in the wild have an empty user password (permissions only).
        doc.decrypt("").map_err(|e| format!("encrypted: {e}"))?;
    }
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if page_ids.is_empty() {
        return Err("no pages".to_string());
    }
    let mut hasher = Hasher::new(&doc, fonts);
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

/// The keys of a font descriptor that hold an embedded font program that may be an sfnt (TrueType or OpenType).
/// `FontFile` (Type 1) has no `head` table and is hashed as it is.
const SFNT_FONT_KEYS: &[&[u8]] = &[b"FontFile2", b"FontFile3"];

/// How embedded font programs are hashed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FontPrograms {
    /// Their bytes, with the sfnt `head` table's times and checksums zeroed ([`normalize_sfnt`]).
    Normalized,
    /// Not at all: a marker stands in for each.
    Omitted,
}

struct Hasher<'a> {
    doc: &'a Document,
    fonts: FontPrograms,
    memo: HashMap<ObjectId, [u8; 32]>,
    in_progress: HashSet<ObjectId>,
}

impl<'a> Hasher<'a> {
    fn new(doc: &'a Document, fonts: FontPrograms) -> Self {
        Self { doc, fonts, memo: HashMap::new(), in_progress: HashSet::new() }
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
            if SFNT_FONT_KEYS.contains(&key.as_slice()) {
                self.feed_font_program(h, value);
            } else {
                self.feed(h, value);
            }
        }
    }

    /// An embedded font program, normalized ([`normalize_sfnt`]) or left out. A referenced one is hashed as
    /// [`Self::feed`] hashes a reference, so a program the normalization doesn't change (a CFF font, or an sfnt
    /// without a usable `head` table) hashes as it did before sc-9164. Not memoized: the font descriptor that holds
    /// it is.
    fn feed_font_program(&mut self, h: &mut Sha256, value: &Object) {
        if self.fonts == FontPrograms::Omitted {
            h.update(b"font-program");
            return;
        }
        match value {
            Object::Stream(stream) => self.feed_stream_as(h, stream, true),
            Object::Reference(id) => match self.doc.get_object(*id) {
                Ok(Object::Stream(stream)) => {
                    let stream = stream.clone();
                    let mut inner = Sha256::new();
                    self.feed_stream_as(&mut inner, &stream, true);
                    h.update(b"R");
                    h.update(inner.finalize());
                }
                _ => self.feed(h, value),
            },
            other => self.feed(h, other),
        }
    }

    fn feed_stream(&mut self, h: &mut Sha256, stream: &Stream) {
        self.feed_stream_as(h, stream, false);
    }

    fn feed_stream_as(&mut self, h: &mut Sha256, stream: &Stream, font_program: bool) {
        let (mut data, decoded) = stream_data(stream);
        if font_program && decoded {
            normalize_sfnt(&mut data);
        }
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

/// Zero what fontTools rewrites each time it saves a font subset, in an sfnt (TrueType or OpenType) font program:
/// `head.modified`, `head.checkSumAdjustment` (a checksum of the whole font) and the table directory's checksum of
/// `head`. Every other byte, the glyphs and metrics above all, still counts. The data is untrusted: anything that
/// isn't a well-formed sfnt with a complete `head` table (a CFF font, a font collection, a truncated directory or
/// table) is left as it is, and nothing here can panic.
fn normalize_sfnt(data: &mut [u8]) {
    const HEAD_MAGIC: u32 = 0x5F0F_3CF5;
    let u16_at = |d: &[u8], at: usize| d.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let u32_at = |d: &[u8], at: usize| d.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let Some(version) = data.get(..4) else { return };
    if !matches!(version, [0, 1, 0, 0] | b"true" | b"OTTO") {
        return;
    }
    let Some(tables) = u16_at(data, 4) else { return };
    // A directory that claims more tables than the data holds isn't a font to trust.
    if 12 + usize::from(tables) * 16 > data.len() {
        return;
    }
    // The table records: tag, checksum, offset, length (16 bytes each), after the 12-byte header.
    let head_record = (0..usize::from(tables)).map(|i| 12 + i * 16).find(|&at| data.get(at..at + 4) == Some(b"head"));
    let Some(record) = head_record else { return };
    let (Some(offset), Some(length)) = (u32_at(data, record + 8), u32_at(data, record + 12)) else { return };
    let (Ok(offset), Ok(length)) = (usize::try_from(offset), usize::try_from(length)) else { return };
    // head: version, fontRevision, checkSumAdjustment (8), magicNumber (12), flags, unitsPerEm, created (20),
    // modified (28..36), and more after it.
    if length < 36 || offset.checked_add(36).is_none_or(|end| end > data.len()) {
        return;
    }
    if u32_at(data, offset + 12) != Some(HEAD_MAGIC) {
        return;
    }
    data[record + 4..record + 8].fill(0);
    data[offset + 8..offset + 12].fill(0);
    data[offset + 28..offset + 36].fill(0);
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

    /// A synthetic TrueType subset: an sfnt with a `head` table (saved at `modified`) and a `glyf` table holding
    /// `glyphs`, with real table checksums and `checkSumAdjustment`, as fontTools writes them.
    fn truetype_subset(modified: u64, glyphs: &[u8]) -> Vec<u8> {
        fn checksum(data: &[u8]) -> u32 {
            data.chunks(4).fold(0u32, |sum, c| {
                let mut word = [0u8; 4];
                word[..c.len()].copy_from_slice(c);
                sum.wrapping_add(u32::from_be_bytes(word))
            })
        }
        let mut head = Vec::new();
        head.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // version
        head.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // fontRevision
        head.extend_from_slice(&0u32.to_be_bytes()); // checkSumAdjustment, filled in below
        head.extend_from_slice(&0x5F0F_3CF5u32.to_be_bytes()); // magicNumber
        head.extend_from_slice(&0x000Bu16.to_be_bytes()); // flags
        head.extend_from_slice(&1000u16.to_be_bytes()); // unitsPerEm
        head.extend_from_slice(&3_600_000_000u64.to_be_bytes()); // created
        head.extend_from_slice(&modified.to_be_bytes()); // modified
        head.extend_from_slice(&[0, 0, 0, 0, 0x03, 0xE8, 0x03, 0xE8]); // xMin, yMin, xMax, yMax
        head.extend_from_slice(&[0, 0, 0, 3, 0, 2, 0, 0, 0, 0]); // macStyle .. glyphDataFormat
        let mut glyf = glyphs.to_vec();
        let tables: [(&[u8; 4], &mut Vec<u8>); 2] = [(b"glyf", &mut glyf), (b"head", &mut head)];
        let mut font = Vec::new();
        font.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        font.extend_from_slice(&2u16.to_be_bytes());
        font.extend_from_slice(&[0, 32, 0, 1, 0, 0]); // searchRange, entrySelector, rangeShift
        let mut offset = 12 + 16 * tables.len();
        let mut bodies = Vec::new();
        for (tag, data) in tables {
            font.extend_from_slice(tag);
            font.extend_from_slice(&checksum(data).to_be_bytes());
            font.extend_from_slice(&(offset as u32).to_be_bytes());
            font.extend_from_slice(&(data.len() as u32).to_be_bytes());
            while data.len() % 4 != 0 {
                data.push(0);
            }
            offset += data.len();
            bodies.extend_from_slice(data);
        }
        font.extend_from_slice(&bodies);
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&font));
        let head_at = 12 + 32 + glyf_len(glyphs.len());
        font[head_at + 8..head_at + 12].copy_from_slice(&adjustment.to_be_bytes());
        font
    }

    fn glyf_len(len: usize) -> usize {
        len.div_ceil(4) * 4
    }

    /// A one-page PDF drawing "Hello" in an embedded TrueType font (`FontFile2`, Flate-compressed).
    fn pdf_with_font(font_program: &[u8], date: &str) -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let pages_id = doc.new_object_id();
        let mut file = Stream::new(dictionary! { "Length1" => font_program.len() as i64 }, font_program.to_vec());
        file.compress().unwrap();
        let file_id = doc.add_object(file);
        let descriptor_id = doc.add_object(dictionary! {
            "Type" => "FontDescriptor",
            "FontName" => "ABCDEF+DejaVuSans",
            "Flags" => 32,
            "FontBBox" => vec![0.into(), 0.into(), 1000.into(), 1000.into()],
            "ItalicAngle" => 0,
            "Ascent" => 800,
            "Descent" => -200,
            "CapHeight" => 700,
            "StemV" => 80,
            "FontFile2" => file_id,
        });
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "TrueType",
            "BaseFont" => "ABCDEF+DejaVuSans",
            "FirstChar" => 72,
            "LastChar" => 72,
            "Widths" => vec![600.into()],
            "FontDescriptor" => descriptor_id,
        });
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 24.into()]),
                Operation::new("Tj", vec![Object::string_literal("Hello")]),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 }),
        );
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        let info_id = doc.add_object(dictionary! { "CreationDate" => Object::string_literal(date) });
        doc.trailer.set("Root", catalog_id);
        doc.trailer.set("Info", info_id);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn ignores_the_time_a_font_subset_was_saved() {
        let glyphs = b"glyph outlines for H, e, l and o";
        let first = truetype_subset(3_900_000_000, glyphs);
        let second = truetype_subset(3_900_000_042, glyphs);
        // The subsets differ in head.modified, head.checkSumAdjustment and the directory's head checksum.
        let differing = first.iter().zip(&second).filter(|(a, b)| a != b).count();
        assert!((3..=12).contains(&differing), "{differing}");
        let a = fingerprint_bytes(&pdf_with_font(&first, "D:20261204100000Z"));
        let b = fingerprint_bytes(&pdf_with_font(&second, "D:20261204100500Z"));
        assert_eq!(a.method, Method::Drawn);
        assert_ne!(a.bytes_sha256, b.bytes_sha256);
        assert_eq!(a.document, b.document);
        assert_eq!(a.pages, b.pages);
    }

    #[test]
    fn a_font_with_other_glyphs_still_changes_the_fingerprint() {
        let a = fingerprint_bytes(&pdf_with_font(&truetype_subset(3_900_000_000, b"glyph outlines, H e l o"), "D:1"));
        let b = fingerprint_bytes(&pdf_with_font(&truetype_subset(3_900_000_000, b"glyph outlines, H e l 0"), "D:1"));
        assert_ne!(a.document, b.document);
        assert_ne!(a.pages, b.pages);
        // The drawing is the same apart from the font program, which compare-runs reports as such.
        let without = |pdf: &[u8]| fingerprint_without_font_programs(pdf).unwrap();
        assert_eq!(
            without(&pdf_with_font(&truetype_subset(1, b"glyph outlines, H e l o"), "D:1")),
            without(&pdf_with_font(&truetype_subset(1, b"glyph outlines, H e l 0"), "D:1"))
        );
    }

    #[test]
    fn a_font_program_left_unchanged_hashes_as_it_did() {
        // A CFF font (FontFile3 /Type1C) isn't an sfnt: normalizing leaves it as it is.
        let mut cff = b"\x01\x00\x04\x02CFF data".to_vec();
        let before = cff.clone();
        normalize_sfnt(&mut cff);
        assert_eq!(cff, before);
    }

    #[test]
    fn malformed_fonts_are_left_alone_without_panicking() {
        let good = truetype_subset(3_900_000_000, b"glyphs");
        let mut cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"true".to_vec(),
            good[..10].to_vec(),              // header cut short
            good[..20].to_vec(),              // directory cut short
            good[..good.len() - 30].to_vec(), // head table cut short
        ];
        // So many tables claimed that the directory runs off the end.
        let mut many = good.clone();
        many[4..6].copy_from_slice(&u16::MAX.to_be_bytes());
        cases.push(many);
        // head's offset past the end, and one that overflows.
        for offset in [u32::MAX, u32::MAX - 10, 10_000] {
            let mut bad = good.clone();
            let record = 12 + 16; // glyf comes first
            bad[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
            cases.push(bad);
        }
        // head too short to hold modified, and a wrong magic number.
        let mut short = good.clone();
        short[12 + 16 + 12..12 + 16 + 16].copy_from_slice(&20u32.to_be_bytes());
        cases.push(short);
        let mut magic = good.clone();
        let head_at = 12 + 32 + glyf_len(6);
        magic[head_at + 12] ^= 0xFF;
        cases.push(magic);
        for case in &mut cases {
            let before = case.clone();
            normalize_sfnt(case);
            assert_eq!(*case, before);
        }
        // A well-formed one is normalized.
        let mut normalized = good.clone();
        normalize_sfnt(&mut normalized);
        assert_ne!(normalized, good);
        // And PDFs embedding the malformed ones still fingerprint.
        for case in &cases {
            assert_eq!(fingerprint_bytes(&pdf_with_font(case, "D:1")).method, Method::Drawn);
        }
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
