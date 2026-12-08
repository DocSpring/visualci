//! Masks drawn from a PDF page's text (sc-10701): where text matching an ignore rule's `pdf_text_patterns` is drawn,
//! the page's pixels aren't compared.
//!
//! The renderer reads each page's text with its position (MuPDF's structured text, [`from_stext`]) into a [`Layout`]:
//! every horizontal line's box, its text and each character's left edge, in the page image's pixels. The server
//! matches the patterns against each line ([`matches`]) on the base and the head page alike, so text that moved is
//! masked where it was and where it is now.
//!
//! A match covers the characters it matched and nothing else: a longer replacement pushes the rest of its line along,
//! and that shift isn't masked. A match never crosses lines, and text that isn't horizontal is left out.

use regex::Regex;
use serde::{Deserialize, Serialize};

/// The most patterns one ignore rule may give.
pub const MAX_PATTERNS: usize = 20;
/// The most masks the patterns make on one page; matches past it aren't masked.
pub const MAX_MATCHES_PER_PAGE: usize = 200;
/// The largest layout one page may have, as JSON.
pub const MAX_LAYOUT_BYTES: usize = 1 << 20;
/// Pixels added around each match, so anti-aliased glyph edges fall inside the mask.
pub const PADDING: u32 = 2;

/// A page's text with its position, in the page image's pixels.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub lines: Vec<Line>,
}

/// One horizontal line of text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    /// The line's box: left, top, right, bottom.
    #[serde(rename = "b")]
    pub bbox: [u32; 4],
    /// The line's text, a character per drawn glyph.
    #[serde(rename = "t")]
    pub text: String,
    /// Each character's left edge, then the last one's right edge: one more than the text's characters.
    #[serde(rename = "x")]
    pub edges: Vec<u32>,
}

/// A masked area made by a pattern: where on the page, and which pattern.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextMask {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub pattern: String,
}

/// Compile patterns.
///
/// # Errors
/// A message naming the first pattern that's empty or doesn't parse, or more than [`MAX_PATTERNS`].
pub fn compile(patterns: &[String]) -> Result<Vec<(String, Regex)>, String> {
    if patterns.len() > MAX_PATTERNS {
        return Err(format!("at most {MAX_PATTERNS} patterns"));
    }
    patterns
        .iter()
        .map(|p| {
            if p.trim().is_empty() {
                return Err("a pattern can't be empty".to_string());
            }
            regex::RegexBuilder::new(p)
                .size_limit(1 << 20)
                .build()
                .map(|r| (p.clone(), r))
                .map_err(|e| format!("pattern {p:?}: {e}"))
        })
        .collect()
}

/// The areas where the patterns match the page's text, padded by [`PADDING`], at most [`MAX_MATCHES_PER_PAGE`].
pub fn matches(layout: &Layout, patterns: &[(String, Regex)]) -> Vec<TextMask> {
    let mut out = Vec::new();
    for line in &layout.lines {
        let starts: Vec<usize> = line.text.char_indices().map(|(i, _)| i).collect();
        if line.edges.len() != starts.len() + 1 {
            continue;
        }
        let char_at = |byte: usize| starts.partition_point(|&s| s < byte);
        for (pattern, regex) in patterns {
            for m in regex.find_iter(&line.text).filter(|m| !m.is_empty()) {
                if out.len() == MAX_MATCHES_PER_PAGE {
                    return out;
                }
                let (first, end) = (char_at(m.start()), char_at(m.end()));
                let (left, right) = (line.edges[first], line.edges[end]);
                let x = left.min(right).saturating_sub(PADDING);
                let y = line.bbox[1].saturating_sub(PADDING);
                out.push(TextMask {
                    x,
                    y,
                    width: left.max(right).saturating_add(PADDING) - x,
                    height: line.bbox[3].max(line.bbox[1]).saturating_add(PADDING) - y,
                    pattern: pattern.clone(),
                });
            }
        }
    }
    out
}

/// The masks for a pair of pages: every match on the base page and every match on the head page, without repeats, so
/// text that moved is masked where it was and where it is. A page without a layout adds none.
pub fn masks_for_pages(base: Option<&Layout>, head: Option<&Layout>, patterns: &[(String, Regex)]) -> Vec<TextMask> {
    let mut out: Vec<TextMask> = Vec::new();
    for mask in [base, head].into_iter().flatten().flat_map(|l| matches(l, patterns)) {
        if !out.contains(&mask) {
            out.push(mask);
        }
    }
    out
}

/// The text with every match of the patterns replaced by `[ignored]`, as `text_patterns` do for text snapshots. Line
/// by line, as [`matches`] matches, so `^` and `$` mean the same in both and no match crosses a line.
pub fn strip(text: &str, patterns: &[(String, Regex)]) -> String {
    let lines = text.split('\n').map(|line| {
        let mut line = std::borrow::Cow::Borrowed(line);
        for (_, regex) in patterns {
            if let std::borrow::Cow::Owned(replaced) = regex.replace_all(&line, snapshot_diff::IGNORED) {
                line = std::borrow::Cow::Owned(replaced);
            }
        }
        line
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// A page's layout from MuPDF's structured text (`mutool draw -F stext`), its points scaled by `scale` (the render's
/// DPI over 72) to the page image's pixels. Lines that aren't horizontal are left out.
pub fn from_stext(xml: &str, scale: f64) -> Layout {
    let px = |v: f64| {
        let v = (v * scale).round();
        if v <= 0.0 {
            0
        } else if v >= f64::from(u32::MAX) {
            u32::MAX
        } else {
            v as u32
        }
    };
    let mut lines = Vec::new();
    let mut current: Option<(Line, f64)> = None;
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else { break };
        let tag = &rest[..close];
        rest = &rest[close + 1..];
        if tag.starts_with("/line") {
            if let Some((mut line, right)) = current.take()
                && !line.text.is_empty()
            {
                line.edges.push(px(right));
                lines.push(line);
            }
        } else if let Some(attrs) = tag.strip_prefix("line ") {
            current = None;
            let horizontal = attr(attrs, "dir").is_none_or(|d| numbers(&d) == [1.0, 0.0]);
            let bbox = numbers(&attr(attrs, "bbox").unwrap_or_default());
            if horizontal && bbox.len() == 4 {
                let b = [px(bbox[0]), px(bbox[1]), px(bbox[2]), px(bbox[3])];
                current = Some((Line { bbox: b, ..Line::default() }, bbox[2]));
            }
        } else if let Some(attrs) = tag.strip_prefix("char ")
            && let Some((line, right)) = current.as_mut()
        {
            let quad = numbers(&attr(attrs, "quad").unwrap_or_default());
            let Some(c) = attr(attrs, "c") else { continue };
            if quad.len() != 8 || c.is_empty() {
                continue;
            }
            let (left, char_right) = (quad[0].min(quad[4]), quad[2].max(quad[6]));
            // A glyph standing for several characters (a ligature) spreads them evenly over its width.
            let count = c.chars().count();
            for (i, ch) in c.chars().enumerate() {
                line.edges.push(px(left + (char_right - left) * i as f64 / count as f64));
                line.text.push(ch);
            }
            *right = char_right;
        }
    }
    Layout { lines }
}

/// An attribute's value, unescaped.
fn attr(attrs: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let mut search = attrs;
    loop {
        let at = search.find(&needle)?;
        let boundary = at == 0 || search.as_bytes()[at - 1].is_ascii_whitespace();
        let after = &search[at + needle.len()..];
        if boundary {
            let end = after.find('"')?;
            return Some(unescape(&after[..end]));
        }
        search = after;
    }
}

fn numbers(s: &str) -> Vec<f64> {
    s.split_ascii_whitespace().filter_map(|n| n.parse().ok()).collect()
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.find(';') else { break };
        let entity = &rest[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "pdf_text_tests.rs"]
mod tests;
