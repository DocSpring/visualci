//! Tests of [`super`]: reading MuPDF's structured text, and masking where patterns match.

use super::*;

const PAGE: &str = include_str!("../tests/fixtures/stext_page.xml");

fn patterns(list: &[&str]) -> Vec<(String, Regex)> {
    compile(&list.iter().map(|p| (*p).to_string()).collect::<Vec<_>>()).expect("patterns")
}

fn line(text: &str, x: u32, y: u32, char_width: u32) -> Line {
    let n = u32::try_from(text.chars().count()).expect("short");
    Line {
        bbox: [x, y, x + n * char_width, y + 10],
        text: text.into(),
        edges: (0..=n).map(|i| x + i * char_width).collect(),
    }
}

#[test]
fn mupdf_structured_text_becomes_lines_in_the_page_images_pixels() {
    let layout = from_stext(PAGE, 1.0);
    let texts: Vec<&str> = layout.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["Generated 2026-12-07 at 0x7f3a2b", "Page footer 12:34"]);
    for l in &layout.lines {
        assert_eq!(l.edges.len(), l.text.chars().count() + 1, "{l:?}");
        assert!(l.edges.windows(2).all(|w| w[0] <= w[1]), "{l:?}");
    }
    assert_eq!(layout.lines[0].bbox, [72, 63, 259, 72]);
    // At 144 DPI everything is twice as far from the corner.
    let doubled = from_stext(PAGE, 2.0);
    assert_eq!(doubled.lines[0].bbox, [144, 126, 519, 145]);
    assert_eq!(doubled.lines[1].edges.last(), Some(&303));
}

#[test]
fn a_footer_date_is_masked_over_its_own_characters_only() {
    let layout = from_stext(PAGE, 2.0);
    let masks = matches(&layout, &patterns(&[r"\d{2}:\d{2}"]));
    assert_eq!(masks.len(), 1);
    let m = &masks[0];
    let footer = &layout.lines[1];
    // "Page footer " is 12 characters: the mask starts at the 13th, and ends at the line's right edge.
    assert_eq!(m.x, footer.edges[12] - PADDING);
    assert_eq!(m.x + m.width, footer.edges[17] + PADDING);
    assert_eq!((m.y, m.y + m.height), (footer.bbox[1] - PADDING, footer.bbox[3] + PADDING));
    assert_eq!(m.pattern, r"\d{2}:\d{2}");
}

#[test]
fn an_object_repr_is_masked_wherever_it_appears() {
    let layout = Layout {
        lines: vec![
            line("<Style object at 0x7f3a2b10c0>", 10, 100, 6),
            line("see <Flowable object at 0x7f00aa>", 10, 200, 6),
            line("no address here", 10, 300, 6),
        ],
    };
    let masks = matches(&layout, &patterns(&["0x[0-9a-f]+"]));
    assert_eq!(masks.len(), 2);
    assert_eq!((masks[0].x, masks[0].width), (10 + 17 * 6 - 2, 12 * 6 + 4));
    assert_eq!(masks[1].y, 198);
}

#[test]
fn text_that_moved_is_masked_where_it_was_and_where_it_is() {
    let base = Layout { lines: vec![line("Printed 2026-12-06", 10, 100, 6)] };
    let head = Layout { lines: vec![line("Printed 2026-12-07", 10, 400, 6)] };
    let p = patterns(&[r"\d{4}-\d{2}-\d{2}"]);
    let masks = masks_for_pages(Some(&base), Some(&head), &p);
    assert_eq!(masks.iter().map(|m| m.y).collect::<Vec<_>>(), [98, 398]);
    // The same place on both pages is masked once.
    assert_eq!(masks_for_pages(Some(&base), Some(&base), &p).len(), 1);
    assert_eq!(masks_for_pages(None, Some(&head), &p).len(), 1);
    assert!(masks_for_pages(None, None, &p).is_empty());
}

#[test]
fn matches_stop_at_the_per_page_limit() {
    let layout = Layout { lines: (0..300).map(|i| line("id 1234", 0, i * 12, 5)).collect() };
    assert_eq!(matches(&layout, &patterns(&[r"\d+"])).len(), MAX_MATCHES_PER_PAGE);
}

#[test]
fn patterns_are_checked_and_limited() {
    assert!(compile(&["(".into()]).is_err());
    assert!(compile(&[" ".into()]).is_err());
    assert!(compile(&vec!["a".to_string(); MAX_PATTERNS + 1]).is_err());
    assert_eq!(compile(&vec!["a".to_string(); MAX_PATTERNS]).map(|p| p.len()), Ok(MAX_PATTERNS));
}

#[test]
fn matched_text_drops_out_of_the_page_text() {
    let p = patterns(&[r"0x[0-9a-f]+", r"\d{2}:\d{2}"]);
    assert_eq!(strip("at 0x7f3a, printed 12:34\nfine", &p), "at [ignored], printed [ignored]\nfine");
    // Line by line, as the masks are matched: anchors are each line's, and no match crosses a line.
    let anchored = patterns(&[r"^Generated .*$", r"a\s+b"]);
    assert_eq!(strip("Title\nGenerated 12:34\na\nb", &anchored), "Title\n[ignored]\na\nb");
}

#[test]
fn escaped_characters_ligatures_and_vertical_lines() {
    let xml = r#"<page><block><line bbox="0 0 30 10" wmode="0" dir="1 0"><font name="F" size="10">
<char quad="0 0 10 0 0 10 10 10" x="0" y="10" c="&lt;"/>
<char quad="10 0 30 0 10 10 30 10" x="10" y="10" c="fi"/>
</font></line>
<line bbox="40 0 50 100" wmode="1" dir="0 1"><font name="F" size="10">
<char quad="40 0 50 0 40 10 50 10" x="40" y="10" c="V"/>
</font></line></block></page>"#;
    let layout = from_stext(xml, 1.0);
    assert_eq!(layout.lines.len(), 1, "the vertical line is left out");
    assert_eq!(layout.lines[0].text, "<fi");
    assert_eq!(layout.lines[0].edges, [0, 10, 20, 30]);
    assert_eq!(unescape("a &amp; b &#x41;&#66; &bogus; &"), "a & b AB &bogus; &");
}
