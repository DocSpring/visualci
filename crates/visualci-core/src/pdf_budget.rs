//! A pixel budget, checked before rasterizing, by the renderer and by the CLI's local drawing: a PDF can ask for a page
//! a few metres wide, or thousands of pages, and drawing that at a high DPI would hold a renderer (or a laptop) for
//! minutes and fill its disk. Page sizes come from each page's
//! CropBox (else MediaBox, inherited through the page tree) and UserUnit, in points (1/72 inch).

use lopdf::{Dictionary, Document, Object};

/// The most pixels one page may have: about A1 at 300 DPI.
pub const MAX_PAGE_PIXELS: f64 = 110_000_000.0;
/// The most pixels a whole document may have: about 1,000 A4 pages at 150 DPI.
pub const MAX_TOTAL_PIXELS: f64 = 2_500_000_000.0;
/// The most pages a document may have.
pub const MAX_PAGES: usize = 2_000;

/// Each page's size in points, or why it couldn't be read. A page whose size can't be read is left out.
pub fn page_sizes(bytes: &[u8]) -> Result<Vec<(f64, f64)>, String> {
    sizes(bytes, false)
}

/// Each page's size in points, for a PDF from someone untrusted: every page must give a box of exactly four finite
/// numbers, or the whole document is refused, so none goes unbudgeted.
pub fn strict_page_sizes(bytes: &[u8]) -> Result<Vec<(f64, f64)>, String> {
    sizes(bytes, true)
}

fn sizes(bytes: &[u8], strict: bool) -> Result<Vec<(f64, f64)>, String> {
    let mut doc = Document::load_mem(bytes).map_err(|e| e.to_string())?;
    if doc.is_encrypted() {
        doc.decrypt("").map_err(|e| format!("encrypted: {e}"))?;
    }
    let ids: Vec<_> = doc.get_pages().into_values().collect();
    let mut out = Vec::with_capacity(ids.len());
    for (n, id) in ids.into_iter().enumerate() {
        let unreadable = || format!("page {} has no page box of four numbers", n + 1);
        let Ok(page) = doc.get_dictionary(id) else {
            if strict {
                return Err(unreadable());
            }
            continue;
        };
        let b = inherited(&doc, page, b"CropBox").or_else(|| inherited(&doc, page, b"MediaBox"));
        let rect = b.and_then(|o| numbers(&doc, &o)).filter(|r| r.len() == 4 && r.iter().all(|v| v.is_finite()));
        let Some(rect) = rect else {
            if strict {
                return Err(unreadable());
            }
            continue;
        };
        let unit = page.get(b"UserUnit").ok().and_then(|o| number(&doc, o)).unwrap_or(1.0).abs().max(f64::MIN_POSITIVE);
        out.push(((rect[2] - rect[0]).abs() * unit, (rect[3] - rect[1]).abs() * unit));
    }
    Ok(out)
}

/// Whether drawing these pages at `dpi` stays within the budget; the error says what's too big.
pub fn check(sizes: &[(f64, f64)], dpi: u32) -> Result<(), String> {
    if sizes.len() > MAX_PAGES {
        return Err(format!("the PDF has {} pages; at most {MAX_PAGES} are drawn", sizes.len()));
    }
    let scale = f64::from(dpi) / 72.0;
    let mut total = 0.0;
    for (i, (w, h)) in sizes.iter().enumerate() {
        let pixels = (w * scale) * (h * scale);
        if pixels > MAX_PAGE_PIXELS {
            return Err(format!(
                "page {} is {:.0} × {:.0} points: {:.0} megapixels at {dpi} DPI, more than the {:.0} a page may have; lower \
                 the project's DPI or fix the page size",
                i + 1,
                w,
                h,
                pixels / 1e6,
                MAX_PAGE_PIXELS / 1e6
            ));
        }
        total += pixels;
    }
    if total > MAX_TOTAL_PIXELS {
        return Err(format!(
            "the PDF is {:.0} megapixels at {dpi} DPI, more than the {:.0} a document may have; lower the project's DPI or \
             split the document",
            total / 1e6,
            MAX_TOTAL_PIXELS / 1e6
        ));
    }
    Ok(())
}

fn inherited(doc: &Document, page: &Dictionary, key: &[u8]) -> Option<Object> {
    let mut dict = page.clone();
    for _ in 0..64 {
        if let Ok(value) = dict.get(key) {
            return Some(value.clone());
        }
        let parent = dict.get(b"Parent").ok()?.as_reference().ok()?;
        dict = doc.get_dictionary(parent).ok()?.clone();
    }
    None
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Object> {
    let mut object = object;
    for _ in 0..32 {
        match object {
            Object::Reference(id) => object = doc.get_object(*id).ok()?,
            other => return Some(other),
        }
    }
    None
}

fn number(doc: &Document, object: &Object) -> Option<f64> {
    match resolve(doc, object)? {
        Object::Integer(i) => Some(*i as f64),
        Object::Real(r) => Some(f64::from(*r)),
        _ => None,
    }
}

fn numbers(doc: &Document, object: &Object) -> Option<Vec<f64>> {
    match resolve(doc, object)? {
        Object::Array(items) => items.iter().map(|o| number(doc, o)).collect(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a4_at_a_normal_dpi_passes_and_a_huge_page_does_not() {
        let a4 = (595.0, 842.0);
        assert!(check(&[a4; 100], 140).is_ok());
        assert!(check(&[a4], 600).is_ok());
        // 200 inches square at 300 DPI: 3.6 gigapixels.
        let e = check(&[(14_400.0, 14_400.0)], 300).unwrap_err();
        assert!(e.contains("page 1") && e.contains("megapixels"), "{e}");
        let e = check(&vec![a4; MAX_PAGES + 1], 72).unwrap_err();
        assert!(e.contains("pages"), "{e}");
        // Many ordinary pages at a high DPI: the document's budget.
        let e = check(&vec![a4; 1_500], 300).unwrap_err();
        assert!(e.contains("the PDF is"), "{e}");
    }

    #[test]
    fn reads_inherited_page_sizes() {
        use lopdf::dictionary;
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id });
        let big = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 100.into(), 50.into()],
            "UserUnit" => 2,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => vec![page.into(), big.into()], "Count" => 2,
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        assert_eq!(page_sizes(&bytes).unwrap(), vec![(595.0, 842.0), (200.0, 100.0)]);
    }

    #[test]
    fn strict_sizes_refuse_a_page_whose_box_isnt_four_numbers() {
        use lopdf::dictionary;
        let pdf = |boxes: Vec<Vec<Object>>| {
            let mut doc = Document::with_version("1.5");
            let pages_id = doc.new_object_id();
            let kids: Vec<Object> = boxes
                .into_iter()
                .map(|b| doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => b }).into())
                .collect();
            let count = i64::try_from(kids.len()).unwrap();
            doc.objects.insert(
                pages_id,
                Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count }),
            );
            let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
            doc.trailer.set("Root", catalog);
            let mut bytes = Vec::new();
            doc.save_to(&mut bytes).unwrap();
            bytes
        };
        let a4 = || vec![0.into(), 0.into(), 595.into(), 842.into()];
        let huge = vec![0.into(), 0.into(), 100_000.into(), 100_000.into(), 0.into()];
        let bytes = pdf(vec![a4(), huge]);
        assert_eq!(page_sizes(&bytes).unwrap(), vec![(595.0, 842.0)], "the lenient reader skips it");
        let e = strict_page_sizes(&bytes).unwrap_err();
        assert!(e.contains("page 2"), "{e}");
        assert_eq!(strict_page_sizes(&pdf(vec![a4(), a4()])).unwrap().len(), 2);
    }
}
