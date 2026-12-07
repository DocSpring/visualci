//! Tests of pdf.rs, kept apart so the module stays readable (and under its length cap).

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

/// A one-page PDF of `width` x 792 drawing `text` with an uncompressed content stream, with the document ID `id`.
fn plain_document(text: &str, width: i64, id: &[u8]) -> Document {
    let mut doc = Document::with_version("1.5");
    doc.trailer.set("ID", Object::Array(vec![Object::string_literal(id), Object::string_literal(id)]));
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let content = format!("BT\n/F1 12 Tf\n100 700 Td\n({text}) Tj\nET\n");
    let contents_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), width.into(), 792.into()],
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
        "Contents" => contents_id,
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1 }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc
}

/// Made-up passwords for the encrypted test PDFs.
const TEST_OWNER: &str = "test-owner";
const TEST_USER: &str = "test-user";

/// That PDF encrypted with a user password (RC4, 128 bits): its key depends on the document ID.
fn password_encrypted(text: &str, width: i64, id: &[u8]) -> Vec<u8> {
    let mut doc = plain_document(text, width, id);
    let state = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
        document: &doc,
        owner_password: TEST_OWNER,
        user_password: TEST_USER,
        key_length: 128,
        permissions: lopdf::Permissions::all(),
    })
    .unwrap();
    doc.encrypt(&state).unwrap();
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

/// Pseudo-random bytes (a fixed LCG: no rand crate here).
fn noise(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 56) as u8
        })
        .collect()
}

/// A PDF laid out as a certificate-encrypted one is (`/Adobe.PubSec`), as written with the content key `seed`: the
/// content stream and every string are that many random-looking bytes, and so is the recipients' sealed key.
fn certificate_encrypted(seed: u64, width: i64) -> Vec<u8> {
    let mut doc = plain_document("Hello", width, &noise(seed, 16));
    let pages = doc.get_pages();
    let page = doc.get_dictionary(*pages.get(&1).unwrap()).unwrap().clone();
    let contents = page.get(b"Contents").unwrap().as_reference().unwrap();
    let len = doc.get_object(contents).unwrap().as_stream().unwrap().content.len();
    doc.objects.insert(contents, Object::Stream(Stream::new(dictionary! {}, noise(seed + 1, len + 16))));
    let encrypt_id = doc.add_object(dictionary! {
        "Filter" => "Adobe.PubSec",
        "SubFilter" => "adbe.pkcs7.s4",
        "V" => 2,
        "Length" => 128,
        "P" => -4,
        "Recipients" => vec![Object::String(noise(seed + 2, 300), lopdf::StringFormat::Hexadecimal)],
    });
    doc.trailer.set("Encrypt", encrypt_id);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

#[test]
fn a_password_encrypted_pdf_written_twice_gets_one_structure_fingerprint() {
    let a = password_encrypted("Hello", 612, b"0123456789abcdef");
    let b = password_encrypted("Hello", 612, b"fedcba9876543210");
    assert_ne!(a, b, "a new document ID gives new bytes");
    let (fa, fb) = (fingerprint_bytes(&a), fingerprint_bytes(&b));
    assert_eq!(fa.method, Method::Structure, "{:?}", fa.error);
    assert!(fa.pages.is_empty());
    assert!(fa.error.as_deref().is_some_and(|e| e.starts_with("encrypted")));
    assert_eq!(fa.document, fb.document);
    assert_ne!(fa.bytes_sha256, fb.bytes_sha256);
}

#[test]
fn a_certificate_encrypted_pdf_written_twice_gets_one_structure_fingerprint() {
    let (a, b) = (certificate_encrypted(1, 612), certificate_encrypted(2, 612));
    assert_ne!(a, b);
    let (fa, fb) = (fingerprint_bytes(&a), fingerprint_bytes(&b));
    assert_eq!(fa.method, Method::Structure, "{:?}", fa.error);
    assert_eq!(fa.document, fb.document, "a new content key and new recipients change nothing");
}

#[test]
fn a_page_size_change_changes_the_structure_fingerprint() {
    let wide = fingerprint_bytes(&password_encrypted("Hello", 612, b"0123456789abcdef"));
    let narrow = fingerprint_bytes(&password_encrypted("Hello", 595, b"0123456789abcdef"));
    assert_eq!(narrow.method, Method::Structure);
    assert_ne!(wide.document, narrow.document);
    let certificate = fingerprint_bytes(&certificate_encrypted(1, 595));
    assert_ne!(certificate.document, fingerprint_bytes(&certificate_encrypted(1, 612)).document);
}

#[test]
fn an_encrypted_edit_of_the_same_length_goes_unseen() {
    // The blind spot, on purpose: the content is encrypted, so only its length counts.
    let hello = fingerprint_bytes(&password_encrypted("Hello", 612, b"0123456789abcdef"));
    let hellp = fingerprint_bytes(&password_encrypted("Hellp", 612, b"0123456789abcdef"));
    assert_eq!(hello.document, hellp.document);
    let longer = fingerprint_bytes(&password_encrypted("Hello!", 612, b"0123456789abcdef"));
    assert_ne!(hello.document, longer.document, "a different length shows");
}

#[test]
fn a_pdf_that_opens_with_an_empty_password_is_still_drawn() {
    let mut doc = plain_document("Hello", 612, b"0123456789abcdef");
    let state = lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V2 {
        document: &doc,
        owner_password: TEST_OWNER,
        user_password: "",
        key_length: 128,
        permissions: lopdf::Permissions::all(),
    })
    .unwrap();
    doc.encrypt(&state).unwrap();
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    assert_eq!(fingerprint_bytes(&out).method, Method::Drawn);
}

#[test]
fn an_encrypted_pdf_whose_pages_cant_be_read_falls_back_to_its_bytes() {
    let mut bytes = password_encrypted("Hello", 612, b"0123456789abcdef");
    // Break the page tree: its root no longer lists any pages.
    let at = bytes.windows(5).position(|w| w == b"/Kids").unwrap();
    bytes[at + 1..at + 5].copy_from_slice(b"Kidz");
    let f = fingerprint_bytes(&bytes);
    assert_eq!(f.method, Method::Bytes, "{f:?}");
}

#[test]
fn an_encrypted_pdfs_structure_says_what_changed() {
    let of = |text, width, id: &[u8]| structure(&password_encrypted(text, width, id)).unwrap();
    let base = of("Hello", 612, b"0123456789abcdef");
    assert_eq!(base.pages.len(), 1);
    assert_eq!((base.pages[0].width, base.pages[0].height), (612.0, 792.0));
    assert!(structure_changes(&base, &of("Hello", 612, b"fedcba9876543210")).is_empty(), "written again");
    assert_eq!(
        structure_changes(&base, &of("Hello", 595, b"0123456789abcdef")),
        vec!["Page 1: 612 × 792 pt → 595 × 792 pt"]
    );
    let longer = structure_changes(&base, &of("Hello there", 612, b"0123456789abcdef"));
    assert_eq!(longer.len(), 1, "{longer:?}");
    assert!(longer[0].starts_with("Page 1: encrypted content "), "{longer:?}");
    let certificate = structure(&certificate_encrypted(1, 612)).unwrap();
    assert_eq!(
        structure_changes(&base, &certificate).last().map(String::as_str),
        Some("The document's settings or its encryption changed")
    );
    assert!(structure(&sample_pdf("Hello", "id", "D:20240101", "ABCDEF")).is_none(), "a PDF that can be drawn");
}

#[test]
fn added_pages_are_listed_with_their_size() {
    let page = |width| StructurePage { width, height: 792.0, content_length: 1204, hash: "a".into() };
    let base = Structure { pages: vec![page(612.0)], settings: "s".into() };
    let head = Structure { pages: vec![page(612.0), page(595.28)], settings: "s".into() };
    assert_eq!(structure_changes(&base, &head), vec!["1 page → 2 pages", "Page 2 added: 595.28 × 792 pt"]);
    assert_eq!(structure_changes(&head, &base), vec!["2 pages → 1 page", "Page 2 removed: 595.28 × 792 pt"]);
}
