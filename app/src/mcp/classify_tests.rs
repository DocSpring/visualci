//! Tests of the MCP's [`super::classify`].

use super::classify;

/// An Office document is a document, known by its name and the ZIP signature, with no fingerprint here: nothing on the
/// server opens it (sc-12360). Without a name the bytes alone say nothing, so it's text, as before.
#[test]
fn an_office_document_is_a_document_known_by_its_name() {
    let zip = b"PK\x03\x04\x14\0\0\0";
    let pptx = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
    assert_eq!(classify(Some("deck.pptx"), zip), ("document", None, pptx));
    assert_eq!(classify(Some("sheet.ODS"), zip), ("document", None, "application/vnd.oasis.opendocument.spreadsheet"));
    assert_eq!(classify(None, zip).0, "text");
    assert_eq!(classify(Some("deck.pptx"), b"slides").0, "text");
}
