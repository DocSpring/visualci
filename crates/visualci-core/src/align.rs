//! Lining up the pages of two versions of a document, so an inserted page is one insertion and not every later page
//! marked as changed.
//!
//! Pages with the same fingerprint are matched first (longest common subsequence). Between two matches, as many
//! unmatched pages on each side are paired by position; otherwise they're paired in order by text similarity when page
//! text is available, or by position when it isn't, and pages left over are insertions or removals.

use serde::{Deserialize, Serialize};

/// Pages whose text is less similar than this aren't paired as "changed": one is removed and the other inserted.
const MIN_PAIR_SIMILARITY: f64 = 0.4;

/// One step of the alignment. Page numbers are 0-based indexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PageOp {
    Unchanged { base: usize, head: usize },
    Changed { base: usize, head: usize },
    Inserted { head: usize },
    Removed { base: usize },
}

/// Align pages by fingerprint, with optional page text (one string per page) for pairing changed pages.
pub fn align_pages(
    base: &[String],
    head: &[String],
    base_text: Option<&[String]>,
    head_text: Option<&[String]>,
) -> Vec<PageOp> {
    let matches = lcs(base, head);
    let mut ops = Vec::new();
    let (mut bi, mut hi) = (0, 0);
    for (mb, mh) in matches.into_iter().chain(std::iter::once((base.len(), head.len()))) {
        pair_gap(bi..mb, hi..mh, base_text, head_text, &mut ops);
        if mb < base.len() && mh < head.len() {
            ops.push(PageOp::Unchanged { base: mb, head: mh });
        }
        bi = mb + 1;
        hi = mh + 1;
    }
    ops
}

/// Index pairs of the longest common subsequence.
fn lcs(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n && j < m {
        if a[i] == b[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// Pair the unmatched pages between two matches, in order, maximising total similarity.
fn pair_gap(
    base: std::ops::Range<usize>,
    head: std::ops::Range<usize>,
    base_text: Option<&[String]>,
    head_text: Option<&[String]>,
    ops: &mut Vec<PageOp>,
) {
    let b: Vec<usize> = base.collect();
    let h: Vec<usize> = head.collect();
    // As many pages changed as were there: they're the same pages, changed. Text decides only when pages were added
    // or removed (a watermark or a translated page can make the text of the same page look unrelated).
    if b.len() == h.len() {
        ops.extend(b.iter().zip(&h).map(|(&base, &head)| PageOp::Changed { base, head }));
        return;
    }
    let sim = |i: usize, j: usize| -> f64 {
        match (base_text, head_text) {
            (Some(bt), Some(ht)) => match (bt.get(b[i]), ht.get(h[j])) {
                (Some(x), Some(y)) => crate::text::similarity(x, y),
                _ => 1.0,
            },
            _ => 1.0,
        }
    };
    // dp[i][j]: best score pairing b[i..] with h[j..].
    let (n, m) = (b.len(), h.len());
    let mut dp = vec![vec![0.0f64; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let s = sim(i, j);
            let pair = if s >= MIN_PAIR_SIMILARITY { s + dp[i + 1][j + 1] } else { f64::MIN };
            dp[i][j] = pair.max(dp[i + 1][j]).max(dp[i][j + 1]);
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let s = sim(i, j);
        if s >= MIN_PAIR_SIMILARITY && (dp[i][j] - (s + dp[i + 1][j + 1])).abs() < 1e-9 {
            ops.push(PageOp::Changed { base: b[i], head: h[j] });
            i += 1;
            j += 1;
        } else if (dp[i][j] - dp[i + 1][j]).abs() < 1e-9 {
            ops.push(PageOp::Removed { base: b[i] });
            i += 1;
        } else {
            ops.push(PageOp::Inserted { head: h[j] });
            j += 1;
        }
    }
    ops.extend(b[i..].iter().map(|&base| PageOp::Removed { base }));
    ops.extend(h[j..].iter().map(|&head| PageOp::Inserted { head }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn an_inserted_page_is_one_insertion() {
        let ops = align_pages(&s(&["a", "b", "c"]), &s(&["a", "x", "b", "c"]), None, None);
        assert_eq!(
            ops,
            vec![
                PageOp::Unchanged { base: 0, head: 0 },
                PageOp::Inserted { head: 1 },
                PageOp::Unchanged { base: 1, head: 2 },
                PageOp::Unchanged { base: 2, head: 3 },
            ]
        );
    }

    #[test]
    fn changed_pages_pair_by_position_without_text() {
        let ops = align_pages(&s(&["a", "b", "c"]), &s(&["a", "B", "c", "d"]), None, None);
        assert_eq!(
            ops,
            vec![
                PageOp::Unchanged { base: 0, head: 0 },
                PageOp::Changed { base: 1, head: 1 },
                PageOp::Unchanged { base: 2, head: 2 },
                PageOp::Inserted { head: 3 },
            ]
        );
    }

    #[test]
    fn text_decides_which_page_changed_and_which_is_new() {
        // Page 2 changed and a new page was inserted before it.
        let base_text = s(&["intro", "Totals\nItem 1\nItem 2\nItem 3"]);
        let head_text = s(&["intro", "Terms and conditions apply", "Totals\nItem 1\nItem 2\nItem 3\nItem 4"]);
        let ops = align_pages(&s(&["a", "b"]), &s(&["a", "x", "y"]), Some(&base_text), Some(&head_text));
        assert_eq!(
            ops,
            vec![
                PageOp::Unchanged { base: 0, head: 0 },
                PageOp::Inserted { head: 1 },
                PageOp::Changed { base: 1, head: 2 },
            ]
        );
    }

    #[test]
    fn equal_gaps_pair_by_position_whatever_the_text() {
        let base_text = s(&["intro", "Item 1"]);
        let head_text = s(&["intro", "Item 1 WATERMARK WATERMARK WATERMARK WATERMARK WATERMARK WATERMARK WATERMARK"]);
        let ops = align_pages(&s(&["a", "b"]), &s(&["x", "y"]), Some(&base_text), Some(&head_text));
        assert_eq!(ops, vec![PageOp::Changed { base: 0, head: 0 }, PageOp::Changed { base: 1, head: 1 }]);
    }
}
