//! A snapshot's new side compared with an earlier build's new side, for reviewers (`detail::review_detail_against`).

use visualci_core::align::{PageOp, align_pages};

use super::super::pages::{self, Page};
use super::ReviewDetail;
use crate::models::Snapshot;
use crate::storage::BlobStore;

/// The comparison of this snapshot's new side with an earlier build's new side (the previous build of the branch,
/// say): "did the fix answer the comment?". A view only: it changes no state, review or credits. Diffs are computed on
/// first use and cached like any other.
///
/// # Errors
/// When an image is missing or can't be diffed.
pub async fn review_detail_against(
    snapshot: &Snapshot,
    store: &BlobStore,
    earlier: &Snapshot,
    settings: &super::super::build_settings::BuildSettings<'_>,
    context: usize,
) -> laravel::Result<ReviewDetail> {
    // The build's own settings decide what counts as a change here too: its threshold, masks and tolerance.
    let (options, mask) = (settings.diff_options(snapshot), settings.image_mask(snapshot));
    let (tolerance, max_changed) = (settings.tolerance(snapshot), settings.max_changed(snapshot));
    let pdf_patterns = &settings.compiled_pdf_text_patterns(snapshot);
    let (old_pages, new_pages) = (
        super::super::compare::render_pages(earlier, pdf_patterns).await?,
        super::super::compare::render_pages(snapshot, pdf_patterns).await?,
    );
    let heads = async |s: &Snapshot| -> laravel::Result<Vec<Page>> {
        let mut rows: Vec<Page> = pages::of(store, s).await?.into_iter().filter(|r| r.head_index.is_some()).collect();
        rows.sort_by_key(|r| r.head_index);
        Ok(rows)
    };
    let (old, new) = (heads(earlier).await?, heads(snapshot).await?);
    let key = |r: &Page| r.head_image.clone().or_else(|| r.head_text.clone()).unwrap_or_default();
    let text =
        |rows: &[Page]| -> Vec<String> { rows.iter().map(|r| r.head_text.clone().unwrap_or_default()).collect() };
    let (old_text, new_text) = (text(&old), text(&new));
    let has_text = old_text.iter().chain(&new_text).any(|t| !t.is_empty());
    let ops = align_pages(
        &old.iter().map(key).collect::<Vec<_>>(),
        &new.iter().map(key).collect::<Vec<_>>(),
        has_text.then_some(old_text.as_slice()),
        has_text.then_some(new_text.as_slice()),
    );
    let row = |position: usize, op: &str, state: &str, b: Option<&Page>, h: Option<&Page>, diff_id: Option<i64>| Page {
        position: i32::try_from(position).unwrap_or(i32::MAX),
        op: op.into(),
        state: state.into(),
        head_index: h.and_then(|h| h.head_index),
        base_index: b.and_then(|b| b.head_index),
        head_image: h.and_then(|h| h.head_image.clone()),
        base_image: b.and_then(|b| b.head_image.clone()),
        head_text: h.and_then(|h| h.head_text.clone()),
        base_text: b.and_then(|b| b.head_text.clone()),
        diff_id,
    };
    let mut rows = Vec::new();
    for (position, op) in ops.iter().enumerate() {
        rows.push(match *op {
            PageOp::Unchanged { base: b, head: h } => {
                row(position, "unchanged", "unchanged", Some(&old[b]), Some(&new[h]), None)
            }
            PageOp::Inserted { head: h } => row(position, "inserted", "changed", None, Some(&new[h]), None),
            PageOp::Removed { base: b } => row(position, "removed", "changed", Some(&old[b]), None, None),
            PageOp::Changed { base: b, head: h } => {
                let (bp, hp) = (&old[b], &new[h]);
                match (&bp.head_image, &hp.head_image) {
                    (Some(bi), Some(hi)) => {
                        // Only this pair's layouts: a long document's would take a lot of memory at once.
                        let at = |i: Option<i32>| usize::try_from(i?).ok();
                        let base_page = at(bp.head_index).and_then(|i| old_pages.get(i));
                        let head_page = at(hp.head_index).and_then(|i| new_pages.get(i));
                        let pair: Vec<_> = [base_page, head_page].into_iter().flatten().collect();
                        let layouts = super::super::renders::layouts(&pair).await?;
                        let (bl, hl) = (
                            base_page.and_then(|p| layouts.get(&p.layout_sha)),
                            head_page.and_then(|p| layouts.get(&p.layout_sha)),
                        );
                        let mask = super::super::compare::with_text_masks(&mask, pdf_patterns, bl, hl);
                        let diff = super::super::diffs::find_or_compute(store, bi, hi, options, &mask, None).await?;
                        let state = super::super::diffs::state_of(&diff, max_changed);
                        row(position, "changed", state, Some(bp), Some(hp), Some(diff.id))
                    }
                    _ => {
                        let state = if bp.head_text == hp.head_text { "unchanged" } else { "changed" };
                        row(position, "changed", state, Some(bp), Some(hp), None)
                    }
                }
            }
        });
    }
    let mut detail = super::detail_of(snapshot, store, context, &rows).await?;
    detail.mark_tolerance(tolerance);
    Ok(detail)
}
