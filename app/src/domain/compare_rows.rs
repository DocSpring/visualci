//! A compared snapshot's page rows ([`page_row`]), and the rows of pages `pages` in visualci.yml leaves out
//! ([`left_out`], sc-12360).

use visualci_core::align::PageOp;
use visualci_core::page_selection::Pages;

use super::super::pages::Page;
use super::super::renders::RenderPage;

/// A page `pages` in visualci.yml leaves out: it differs from its base, but nobody asked for it to be compared.
pub const NOT_COMPARED: &str = "not_compared";

pub(super) fn page_row(
    position: usize,
    op: &str,
    state: &str,
    head: Option<(usize, &RenderPage)>,
    base: Option<(usize, &RenderPage)>,
    diff_id: Option<i64>,
) -> Page {
    let image = |p: &RenderPage| (!p.image.is_empty()).then(|| p.image.clone());
    let index = |i: usize| i32::try_from(i).unwrap_or(i32::MAX);
    Page {
        position: index(position),
        op: op.to_string(),
        state: state.to_string(),
        head_index: head.map(|(i, _)| index(i)),
        base_index: base.map(|(i, _)| index(i)),
        head_image: head.and_then(|(_, p)| image(p)),
        base_image: base.and_then(|(_, p)| image(p)),
        head_text: head.map(|(_, p)| p.text.clone()),
        base_text: base.map(|(_, p)| p.text.clone()),
        diff_id,
    }
}

/// The row of an aligned pair whose pages are both outside their side's selection: `not_compared`, with no diff. Every
/// page was still drawn and aligned, so `last` and an inserted page find their pair. `None` for a pair to compare, and
/// for an unchanged pair, which stays unchanged.
pub(super) fn left_out(
    selection: Option<&Pages>,
    position: usize,
    op: PageOp,
    base: &[RenderPage],
    head: &[RenderPage],
) -> Option<Page> {
    let p = selection?;
    let (b, h) = match op {
        PageOp::Unchanged { .. } => return None,
        PageOp::Inserted { head: h } => (None, Some(h)),
        PageOp::Removed { base: b } => (Some(b), None),
        PageOp::Changed { base: b, head: h } => (Some(b), Some(h)),
    };
    if b.is_some_and(|b| p.selects(b, base.len())) || h.is_some_and(|h| p.selects(h, head.len())) {
        return None;
    }
    let op = match op {
        PageOp::Inserted { .. } => "inserted",
        PageOp::Removed { .. } => "removed",
        _ => "changed",
    };
    Some(page_row(position, op, NOT_COMPARED, h.map(|h| (h, &head[h])), b.map(|b| (b, &base[b])), None))
}
