//! What an encrypted PDF's structure fingerprint is made of, kept so a reviewer can be told what changed (sc-10569):
//! each page's size, the length of its encrypted content and a hash of the rest of it (resources, annotations), and a
//! hash of the document's settings and encryption. [`changes`] says in words how two of them differ.

use lopdf::{Object, ObjectId};
use serde::{Deserialize, Serialize};

use super::{FontPrograms, Hasher, encrypted_settings, open_encrypted};

/// An encrypted PDF's structure, as the renderer reports it with a render that has no pages.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Structure {
    pub pages: Vec<StructurePage>,
    /// The document settings and how it's encrypted, hashed (short hex).
    pub settings: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructurePage {
    /// The media box's size, in points.
    pub width: f64,
    pub height: f64,
    /// The bytes of the page's content streams, still encrypted.
    pub content_length: u64,
    /// The page's structure fingerprint (short hex): its boxes, resources and annotations too.
    pub hash: String,
}

/// The most pages a structure keeps: past it, `changes` speaks of the first ones only.
const MAX_PAGES: usize = 2_000;

/// How many differences [`changes`] lists before it sums up the rest.
const MAX_CHANGES: usize = 20;

/// The structure of an encrypted PDF that doesn't open with an empty password; `None` when it isn't one, or its page
/// tree can't be read without the password (its fingerprint is then its bytes).
#[must_use]
pub fn structure(bytes: &[u8]) -> Option<Structure> {
    if super::drawn_fingerprint(bytes).is_ok() {
        return None;
    }
    let doc = open_encrypted(bytes).ok()?;
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if page_ids.is_empty() {
        return None;
    }
    let mut hasher = Hasher::new(&doc, FontPrograms::Normalized);
    hasher.structure = true;
    let pages = page_ids
        .iter()
        .take(MAX_PAGES)
        .map(|id| {
            let (width, height, content_length) = match doc.get_dictionary(*id) {
                Ok(page) => {
                    let (w, h) = size(&hasher, hasher.inherited(page, b"MediaBox"));
                    (w, h, content_length(&hasher, page))
                }
                Err(_) => (0.0, 0.0, 0),
            };
            StructurePage { width, height, content_length, hash: short(&hasher.page(*id)) }
        })
        .collect();
    let settings = short(&encrypted_settings(&mut hasher));
    Some(Structure { pages, settings })
}

/// What changed from `base` to `head`, one line each, page by page: the page count, each page's size, the length of its
/// encrypted content, the rest of it, and the document's settings. Empty when they're the same.
#[must_use]
pub fn changes(base: &Structure, head: &Structure) -> Vec<String> {
    let mut out = Vec::new();
    let (b, h) = (base.pages.len(), head.pages.len());
    if b != h {
        out.push(format!("{} → {}", plural(b, "page"), plural(h, "page")));
    }
    for (i, (bp, hp)) in base.pages.iter().zip(&head.pages).enumerate() {
        let n = i + 1;
        let before = out.len();
        if (bp.width, bp.height) != (hp.width, hp.height) {
            out.push(format!("Page {n}: {} → {}", points(bp), points(hp)));
        }
        if bp.content_length != hp.content_length {
            out.push(format!(
                "Page {n}: encrypted content {} → {}",
                bytes(bp.content_length),
                bytes(hp.content_length)
            ));
        }
        if out.len() == before && bp.hash != hp.hash {
            out.push(format!("Page {n}: its fonts, images, annotations or other resources changed"));
        }
    }
    for (i, page) in head.pages.iter().enumerate().skip(b) {
        out.push(format!("Page {} added: {}", i + 1, points(page)));
    }
    for (i, page) in base.pages.iter().enumerate().skip(h) {
        out.push(format!("Page {} removed: {}", i + 1, points(page)));
    }
    if base.settings != head.settings {
        out.push("The document's settings or its encryption changed".to_string());
    }
    if out.len() > MAX_CHANGES {
        let rest = out.len() - MAX_CHANGES;
        out.truncate(MAX_CHANGES);
        out.push(format!("…and {} more", plural(rest, "change")));
    }
    out
}

fn size(hasher: &Hasher, media_box: Option<Object>) -> (f64, f64) {
    let Some(Object::Array(corners)) = media_box.as_ref().and_then(|o| hasher.resolve(o)).cloned() else {
        return (0.0, 0.0);
    };
    let n: Vec<f64> = corners.iter().filter_map(|c| number(hasher.resolve(c)?)).collect();
    match n[..] {
        [x1, y1, x2, y2] => ((x2 - x1).abs(), (y2 - y1).abs()),
        _ => (0.0, 0.0),
    }
}

fn number(object: &Object) -> Option<f64> {
    match object {
        Object::Integer(i) => i32::try_from(*i).ok().map(f64::from),
        Object::Real(r) => Some(f64::from(*r)),
        _ => None,
    }
}

fn content_length(hasher: &Hasher, page: &lopdf::Dictionary) -> u64 {
    let parts = match page.get(b"Contents").ok().and_then(|c| hasher.resolve(c)) {
        Some(Object::Array(parts)) => parts.clone(),
        Some(other) => vec![other.clone()],
        None => Vec::new(),
    };
    parts
        .iter()
        .filter_map(|p| match hasher.resolve(p) {
            Some(Object::Stream(s)) => Some(s.content.len() as u64),
            _ => None,
        })
        .sum()
}

fn short(hash: &[u8; 32]) -> String {
    hex::encode(&hash[..8])
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") }
}

/// "612 × 792 pt", with at most two decimals.
fn points(page: &StructurePage) -> String {
    let fmt = |v: f64| {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    format!("{} × {} pt", fmt(page.width), fmt(page.height))
}

/// "1,204 bytes".
fn bytes(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n == 1 { format!("{out} byte") } else { format!("{out} bytes") }
}
