use super::*;

#[test]
fn an_office_file_is_known_by_its_extension_and_the_zip_signature() {
    let zip = b"PK\x03\x04rest";
    assert_eq!(content_type("reports/Q3.DOCX", zip), Some(FORMATS[0].1));
    assert_eq!(content_type("deck.odp", zip), Some(FORMATS[5].1));
    // Not a ZIP archive, whatever its name; and a ZIP archive with another name
    assert_eq!(content_type("notes.docx", b"plain text"), None);
    assert_eq!(content_type("bundle.zip", zip), None);
    assert_eq!(content_type("docx", zip), None);
    assert!(is_office(FORMATS[2].1));
    assert!(!is_office("application/pdf"));
    assert_eq!(extension(FORMATS[4].1), Some("ods"));
}

#[cfg(feature = "office")]
mod archives {
    use std::io::Write;

    use super::super::*;

    /// A ZIP archive of these parts, each stored with its contents.
    fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, contents) in parts {
            out.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(contents.as_bytes()).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    fn docx(body: &str, saved: &str) -> Vec<u8> {
        archive(&[
            ("[Content_Types].xml", "<Types/>"),
            ("docProps/core.xml", saved),
            ("docProps/app.xml", "<TotalTime>3</TotalTime>"),
            ("word/document.xml", body),
        ])
    }

    #[test]
    fn the_archive_says_which_format_it_is() {
        assert_eq!(sniff(&docx("<w:body/>", "")), Some(FORMATS[0].1));
        let xlsx = archive(&[("[Content_Types].xml", "<Types/>"), ("xl/workbook.xml", "<workbook/>")]);
        assert_eq!(sniff(&xlsx), Some(FORMATS[1].1));
        let odp = archive(&[("mimetype", "application/vnd.oasis.opendocument.presentation"), ("content.xml", "")]);
        assert_eq!(sniff(&odp), Some(FORMATS[5].1));
        // An OpenDocument drawing (ODG) and a plain ZIP archive aren't formats VisualCI converts
        let odg = archive(&[("mimetype", "application/vnd.oasis.opendocument.graphics")]);
        assert_eq!(sniff(&odg), None);
        assert_eq!(sniff(&archive(&[("readme.txt", "hello")])), None);
        assert_eq!(sniff(b"%PDF-1.7"), None);
    }

    #[test]
    fn saving_again_keeps_the_fingerprint_and_an_edit_changes_it() {
        let first = docx("<w:t>Total 10</w:t>", "<modified>2026-12-01</modified>");
        let saved_again = docx("<w:t>Total 10</w:t>", "<modified>2026-12-13</modified>");
        let edited = docx("<w:t>Total 12</w:t>", "<modified>2026-12-01</modified>");
        assert_ne!(first, saved_again);
        assert_eq!(fingerprint(&first), fingerprint(&saved_again));
        assert_ne!(fingerprint(&first), fingerprint(&edited));
        assert_eq!(fingerprint(&first).len(), 64);
        // The parts' order in the archive doesn't matter; a thumbnail doesn't either
        let reordered = archive(&[
            ("word/document.xml", "<w:t>Total 10</w:t>"),
            ("Thumbnails/thumbnail.png", "png bytes"),
            ("[Content_Types].xml", "<Types/>"),
        ]);
        assert_eq!(fingerprint(&first), fingerprint(&reordered));
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/fixtures/office/{name}", env!("CARGO_MANIFEST_DIR"))).expect("the fixture")
    }

    /// This part of `bytes`'s archive replaced with what `edit` makes of it.
    fn with_part(bytes: &[u8], name: &str, edit: impl Fn(String) -> String) -> Vec<u8> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let part = entry.name().unwrap().to_string();
            let mut contents = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut contents).unwrap();
            if part == name {
                contents = edit(String::from_utf8(contents).unwrap()).into_bytes();
            }
            out.start_file(part, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(&contents).unwrap();
        }
        out.finish().unwrap().into_inner()
    }

    #[test]
    fn a_deck_and_a_letter_libreoffice_saved_twice_keep_one_fingerprint() {
        // The renderer's LibreOffice (26.8) exported tests/fixtures/office's pairs from the renderer's deck.fodp and
        // letter.fodt twice (sc-12780). The deck's slide-number fields got new IDs, and the letter's settings a new
        // editing session ID.
        for (once, again, part, from, to) in [
            ("deck-saved-once.pptx", "deck-saved-again.pptx", "ppt/slides/slide1.xml", "<a:t>", "<a:t>Edited "),
            ("letter-saved-once.odt", "letter-saved-again.odt", "settings.xml", ">false<", ">true<"),
        ] {
            let (once, again) = (fixture(once), fixture(again));
            assert_ne!(once, again);
            assert_eq!(fingerprint(&once), fingerprint(&again));
            // An edit to the slide's text, or to one of the letter's other settings, still changes it
            let edited = with_part(&once, part, |xml| xml.replacen(from, to, 1));
            assert_ne!(fingerprint(&edited), fingerprint(&once), "{part}");
        }
    }

    #[test]
    fn an_archive_that_cant_be_read_has_its_bytes_hash() {
        let broken = b"PK\x03\x04 not really an archive".to_vec();
        assert_eq!(fingerprint(&broken), crate::sha256_hex(&broken));
    }

    /// A ZIP archive of one part of `size` zero bytes, deflated (a few hundred bytes a megabyte).
    fn zeros(size: usize) -> Vec<u8> {
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        out.start_file("word/document.xml", options).unwrap();
        out.write_all(&vec![0; size]).unwrap();
        out.finish().unwrap().into_inner()
    }

    #[test]
    fn an_archive_that_expands_past_the_limit_has_its_bytes_hash() {
        let bomb = zeros(4 << 20);
        assert!(bomb.len() < 64 << 10, "{} bytes", bomb.len());
        assert_eq!(parts_fingerprint(&bomb, 1 << 20), None);
        assert!(parts_fingerprint(&bomb, 4 << 20).is_some());
        // An archive that understates its part's size (rewritten to 1 KiB in the central directory, offset 24 of the
        // part's header) gets past the declared sizes, and fails once the part is read past what it declared
        let mut lying = bomb.clone();
        let central = lying.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        lying[central + 24..central + 28].copy_from_slice(&1024u32.to_le_bytes());
        let started = std::time::Instant::now();
        assert_eq!(parts_fingerprint(&lying, 1 << 20), None);
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "{:?}", started.elapsed());
        assert_eq!(fingerprint(&lying), crate::sha256_hex(&lying));
    }

    #[test]
    fn an_archive_that_says_it_expands_past_a_gibibyte_is_refused_before_reading() {
        // One part declared at 2 GiB in the central directory: refused at once, without inflating anything
        let mut huge = zeros(1024);
        let central = huge.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        huge[central + 24..central + 28].copy_from_slice(&(2u32 << 30).to_le_bytes());
        let started = std::time::Instant::now();
        assert_eq!(fingerprint(&huge), crate::sha256_hex(&huge));
        assert!(started.elapsed() < std::time::Duration::from_millis(200), "{:?}", started.elapsed());
    }
}
