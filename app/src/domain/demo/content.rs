//! The demo's made-up content: app screens, PDF pages (drawn, with their text layouts), JSON, HTML and text.

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};

use super::Item;

// Drawing. Simple flat shapes, so the images are small and the same on every machine.

pub(super) const PAGE_W: u32 = 420;
pub(super) const PAGE_H: u32 = 594;
/// Paper sizes at 72 dpi: a page that moves from one to the other changed size, and the snapshot page names them.
pub(super) const LETTER: [u32; 2] = [612, 792];
pub(super) const A4: [u32; 2] = [595, 842];

/// A seeded PDF's page.
#[derive(Clone)]
pub(super) struct PdfPage {
    /// Lines of text, drawn as bars and recorded as the page's text.
    pub(super) lines: Vec<&'static str>,
    pub(super) accent: [u8; 3],
    /// Its size in pixels: [`PAGE_W`] by [`PAGE_H`], or a paper size at 72 dpi ([`LETTER`], [`A4`]).
    pub(super) size: [u32; 2],
    /// How wide each character is drawn, in pixels: 6, or 7 for a runner whose new OS draws its font wider.
    pub(super) glyph: u32,
    /// A real render (a PNG) to draw as the page in place of its bars: its pixels are its fingerprint.
    pub(super) render: Option<&'static [u8]>,
}

/// The pages drawn on another paper size.
pub(super) fn on_paper(pages: Vec<PdfPage>, size: [u32; 2]) -> Vec<PdfPage> {
    pages.into_iter().map(|p| PdfPage { size, ..p }).collect()
}

/// The web app's first two commits on main.
pub(super) const WEB_C1: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
pub(super) const WEB_C2: &str = "b2c3d4e5f60718293a4b5c6d7e8f901234567890";

/// The web app's snapshots on main before anything changed.
pub(super) fn web_items() -> Vec<Item> {
    vec![
        Item::Image { name: "dashboard/1440-light", png: screen(720, 450, Screen::default()) },
        Item::Image { name: "dashboard/390-light", png: screen(195, 420, Screen::default()) },
        Item::Image { name: "settings/1440-light", png: screen(720, 450, Screen { cards: 2, ..Screen::default() }) },
        Item::Image { name: "signup/1440-light", png: screen(720, 450, Screen { cards: 1, ..Screen::default() }) },
        Item::Image { name: "pricing/1440-light", png: screen(720, 450, Screen { cards: 2, ..Screen::default() }) },
        Item::Pdf { name: "receipt.pdf", pages: printed("Printed 9:14 AM", false) },
        Item::Text { name: "api/orders.json", content_type: "application/json", text: orders_json(false) },
        Item::Text { name: "emails/welcome.html", content_type: "text/html", text: welcome_html(false) },
        Item::Text { name: "cli/help.txt", content_type: "text/plain", text: help_text(false) },
    ]
}

pub(super) fn png(image: &RgbaImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).expect("encoding a PNG in memory");
    out.into_inner()
}

pub(super) fn rect(image: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32, rgb: [u8; 3]) {
    let (iw, ih) = image.dimensions();
    for py in y.min(ih)..(y + h).min(ih) {
        for px in x.min(iw)..(x + w).min(iw) {
            image.put_pixel(px, py, Rgba([rgb[0], rgb[1], rgb[2], 255]));
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Screen {
    pub(super) cards: u32,
    pub(super) button: [u8; 3],
    pub(super) footer: bool,
    /// A one-pixel line this many pixels long under the subheading: a change small enough for a tolerance.
    pub(super) mark: u32,
}

impl Default for Screen {
    fn default() -> Self {
        Self { cards: 3, button: [37, 99, 235], footer: false, mark: 0 }
    }
}

/// A made-up app screen: a top bar, a heading, a button and a row of cards.
pub(super) fn screen(w: u32, h: u32, s: Screen) -> Vec<u8> {
    let mut image = RgbaImage::from_pixel(w, h, Rgba([248, 250, 252, 255]));
    rect(&mut image, 0, 0, w, 36, [15, 23, 42]);
    rect(&mut image, 16, 12, 60, 12, [226, 232, 240]);
    rect(&mut image, 24, 60, w / 3, 18, [30, 41, 59]);
    rect(&mut image, 24, 88, w / 2, 8, [148, 163, 184]);
    rect(&mut image, 24, 100, s.mark, 1, [148, 163, 184]);
    rect(&mut image, 24, 110, 96.min(w - 48), 28, s.button);
    let gap = 16;
    let card_w = (w - 48 - gap * (s.cards - 1)) / s.cards;
    for i in 0..s.cards {
        let x = 24 + i * (card_w + gap);
        rect(&mut image, x, 160, card_w, 140.min(h.saturating_sub(200)), [255, 255, 255]);
        rect(&mut image, x + 12, 176, card_w.saturating_sub(24), 10, [100, 116, 139]);
        rect(&mut image, x + 12, 196, card_w / 2, 8, [203, 213, 225]);
    }
    if s.footer {
        rect(&mut image, 0, h - 40, w, 40, [226, 232, 240]);
        rect(&mut image, 24, h - 26, 120, 10, [100, 116, 139]);
    }
    png(&image)
}

/// A PDF page: a coloured header band and a grey bar per line of text, as wide as the line.
pub(super) fn page_png(page: &PdfPage) -> Vec<u8> {
    if let Some(render) = page.render {
        return render.to_vec();
    }
    let [w, h] = page.size;
    let mut image = RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]));
    rect(&mut image, 32, 32, w - 64, 40, page.accent);
    for (i, line) in page.lines.iter().enumerate() {
        let width = (u32::try_from(line.len()).unwrap_or(u32::MAX).saturating_mul(page.glyph)).min(w - 64);
        let y = 96 + u32::try_from(i).unwrap_or(0) * 22;
        rect(&mut image, 32, y, width, 9, [71, 85, 105]);
    }
    png(&image)
}

/// A page's fingerprint, as a renderer's would tell pages apart: its text, and its size or glyph width when they're
/// another page's (a page on another paper, or drawn in a wider font, is another page). A real render's pixels.
pub(super) fn page_fingerprint(page: &PdfPage, text: &str) -> String {
    if let Some(render) = page.render {
        visualci_core::sha256_hex(render)
    } else if page.size == [PAGE_W, PAGE_H] && page.glyph == 6 {
        visualci_core::sha256_hex(text.as_bytes())
    } else if page.glyph == 6 {
        visualci_core::sha256_hex(format!("{text}\n{}x{}", page.size[0], page.size[1]).as_bytes())
    } else {
        let [w, h] = page.size;
        visualci_core::sha256_hex(format!("{text}\n{w}x{h}\nglyph {}", page.glyph).as_bytes())
    }
}

/// A page's layout ([`visualci_core::pdf_text::Layout`]) as JSON: each line where [`page_png`] draws its bar, a
/// character every `glyph` px.
pub(super) fn page_layout(page: &PdfPage) -> String {
    let lines: Vec<serde_json::Value> = page
        .lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let (n, top) = (u32::try_from(line.len()).unwrap_or(0), 96 + u32::try_from(i).unwrap_or(0) * 22);
            let g = page.glyph;
            let x: Vec<u32> = (0..=n).map(|c| 32 + c * g).collect();
            serde_json::json!({ "b": [32, top, 32 + n * g, top + 9], "t": line, "x": x })
        })
        .collect();
    serde_json::json!({ "lines": lines }).to_string()
}

/// The web app's receipts' print time, masked by its project's rule.
pub(super) const PRINT_TIME: &str = r"\d{1,2}:\d{2} [AP]M";

/// A receipt with the time it was printed under its date.
/// The web app's receipt, printed at `at`: its totals first, then the page with the print time (which a rule masks).
/// Totals first so the change a build makes there is the snapshot page's first page, and the screenshots' crop shows
/// its box; the masked page starts folded below it.
pub(super) fn printed(at: &'static str, changed: bool) -> Vec<PdfPage> {
    let mut pages = receipt(changed);
    pages[0].lines.insert(3, at);
    pages.swap(0, 1);
    pages
}

pub(super) fn receipt(changed: bool) -> Vec<PdfPage> {
    let blue = [37, 99, 235];
    let mut pages = vec![
        PdfPage {
            lines: vec!["Receipt #10422", "Acme Inc.", "20 November 2026", "Billed to: Example Customer"],
            accent: blue,
            size: [PAGE_W, PAGE_H],
            glyph: 6,
            render: None,
        },
        PdfPage {
            lines: if changed {
                vec!["Widget x 2   $40.00", "Gadget x 1   $25.00", "Subtotal     $65.00", "Total        $71.50"]
            } else {
                vec!["Widget x 2   $40.00", "Gadget x 1   $25.00", "Total        $65.00"]
            },
            accent: blue,
            size: [PAGE_W, PAGE_H],
            glyph: 6,
            render: None,
        },
    ];
    if changed {
        pages.push(PdfPage {
            lines: vec!["Tax summary", "GST 10%      $6.50", "Registered for GST"],
            accent: [22, 163, 74],
            size: [PAGE_W, PAGE_H],
            glyph: 6,
            render: None,
        });
    }
    pages
}

pub(super) fn orders_json(changed: bool) -> String {
    let currency = if changed { r#", "currency": "USD""# } else { "" };
    format!(
        "{{\n  \"orders\": [\n    {{ \"id\": \"ord_1001\", \"status\": \"paid\", \"total\": 6500{currency} }},\n    \
         {{ \"id\": \"ord_1002\", \"status\": \"{}\", \"total\": 1200{currency} }}\n  ],\n  \"has_more\": false\n}}\n",
        if changed { "refunded" } else { "pending" }
    )
}

pub(super) fn welcome_html(changed: bool) -> String {
    format!(
        "<html>\n<body>\n  <h1>Welcome to Acme</h1>\n  <p>Thanks for signing up.</p>\n  \
         <a href=\"https://example.com/start\" class=\"button\">{}</a>\n</body>\n</html>\n",
        if changed { "Start your trial" } else { "Get started" }
    )
}

pub(super) fn help_text(changed: bool) -> String {
    let mut text = String::from(
        "Usage: acme <command>\n\nCommands:\n  login     Sign in\n  deploy    Deploy the current directory\n",
    );
    if changed {
        text.push_str("  rollback  Go back to the previous deploy\n");
    }
    text.push_str("  logs      Show recent logs\n");
    text
}

pub(super) fn feed(items: usize) -> String {
    let mut text = String::from("<rss version=\"2.0\">\n<channel>\n");
    for i in 1..=items {
        text.push_str(&format!("  <item><title>Post {i}</title></item>\n"));
    }
    text.push_str("</channel>\n</rss>\n");
    text
}
