use std::io::Write;

use super::*;

/// What [`Blanking`] passes on for `parts`, written one after another, and how many bytes it counted.
fn blank(parts: &[&[u8]]) -> (String, u64) {
    let mut writer = Blanking::new(Vec::new());
    for part in parts {
        writer.write_all(part).unwrap();
    }
    let read = writer.read;
    (String::from_utf8(writer.finish().unwrap()).unwrap(), read)
}

/// The same bytes, written in every way of splitting them in two, and one byte at a time.
fn every_split(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out: Vec<String> = (0..=bytes.len()).map(|at| blank(&[&bytes[..at], &bytes[at..]]).0).collect();
    out.push(blank(&bytes.chunks(1).collect::<Vec<_>>()).0);
    out
}

#[test]
fn a_field_id_and_an_editing_session_id_are_left_out() {
    let master = r#"<p:sp><a:fld id="{B8A21369-0F3C-4E6B-9A8B-6B3D2C1E0F11}" type="slidenum"><a:t>&lt;#&gt;</a:t></a:fld></p:sp>"#;
    let expected = r#"<p:sp><a:fld id="" type="slidenum"><a:t>&lt;#&gt;</a:t></a:fld></p:sp>"#;
    for out in every_split(master) {
        assert_eq!(out, expected);
    }
    let settings = r#"<config:config-item config:name="RsidRoot" config:type="int">2016596</config:config-item><config:config-item config:name="Rsid" config:type="int">2016596</config:config-item><config:config-item config:name="TabsRelativeToIndent" config:type="boolean">false</config:config-item>"#;
    let expected = r#"<config:config-item config:name="RsidRoot" config:type="int"></config:config-item><config:config-item config:name="Rsid" config:type="int"></config:config-item><config:config-item config:name="TabsRelativeToIndent" config:type="boolean">false</config:config-item>"#;
    for out in every_split(settings) {
        assert_eq!(out, expected);
    }
    assert_eq!(blank(&[settings.as_bytes()]).1, settings.len() as u64);
}

#[test]
fn everything_else_passes_as_it_was() {
    for text in [
        // Near misses: other attributes and settings, a `<` inside a start, a start the part ends in
        r#"<a:fl id="x"/><a:fldSimple id="{1}"/><a:<a:fld type="slidenum" id="{2}"/>"#,
        r#"<config:config-item config:name="RsidX" config:type="int">7</config:config-item>"#,
        "plain text, then < and <a and <a:fld id=",
        // A value too long to be a GUID or a number is no value of these
        &format!(r#"<a:fld id="{}">"#, "9".repeat(MAX_VALUE + 1)),
        &format!(r#"<a:fld id="{}"#, "9".repeat(MAX_VALUE + 1)),
        // A value the part ends in, never closed
        r#"<a:fld id="{B8A2"#,
    ] {
        for out in every_split(text) {
            assert_eq!(out, text);
        }
    }
    // The longest value that is blanked
    let longest = format!(r#"<a:fld id="{}">"#, "9".repeat(MAX_VALUE));
    assert_eq!(blank(&[longest.as_bytes()]).0, r#"<a:fld id="">"#);
}
