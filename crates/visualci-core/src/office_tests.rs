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

    #[test]
    fn an_archive_that_cant_be_read_has_its_bytes_hash() {
        let broken = b"PK\x03\x04 not really an archive".to_vec();
        assert_eq!(fingerprint(&broken), crate::sha256_hex(&broken));
    }
}
