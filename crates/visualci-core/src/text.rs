//! Text diffs for document pages: what changed on a page, and which lines moved to another page. For page-break
//! regressions the moved lines are often the clearest signal ("Item 45: page 2 → page 3").

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use similar::{ChangeTag, TextDiff};

/// Similarity of two texts, 0..1, by lines.
pub fn similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    f64::from(TextDiff::from_lines(a, b).ratio())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineChange {
    /// `"+"`, `"-"` or `" "`.
    pub tag: String,
    pub text: String,
    /// 1-based line numbers in the base and head texts (a removed line has no head line, an added one no base line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_line: Option<usize>,
}

/// A line diff of one page, with unchanged lines left out except `context` lines around each change.
pub fn page_diff(base: &str, head: &str, context: usize) -> Vec<LineChange> {
    let diff = TextDiff::from_lines(base, head);
    let mut out = Vec::new();
    for group in diff.grouped_ops(context) {
        for op in group {
            for change in diff.iter_changes(&op) {
                let tag = match change.tag() {
                    ChangeTag::Delete => "-",
                    ChangeTag::Insert => "+",
                    ChangeTag::Equal => " ",
                };
                out.push(LineChange {
                    tag: tag.to_string(),
                    text: change.value().trim_end_matches('\n').to_string(),
                    base_line: change.old_index().map(|i| i + 1),
                    head_line: change.new_index().map(|i| i + 1),
                });
            }
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovedLine {
    pub text: String,
    /// 0-based page indexes.
    pub from_page: usize,
    pub to_page: usize,
}

/// Lines that appear once in each version and are on a different page in the head version. Lines shorter than 3
/// characters (page numbers, bullets) are ignored.
pub fn moved_lines(base_pages: &[String], head_pages: &[String]) -> Vec<MovedLine> {
    fn unique_lines(pages: &[String]) -> HashMap<String, usize> {
        let mut seen: HashMap<String, Option<usize>> = HashMap::new();
        for (page, text) in pages.iter().enumerate() {
            for line in text.lines().map(str::trim).filter(|l| l.chars().count() >= 3) {
                seen.entry(line.to_string()).and_modify(|p| *p = None).or_insert(Some(page));
            }
        }
        seen.into_iter().filter_map(|(line, page)| page.map(|p| (line, p))).collect()
    }
    let base = unique_lines(base_pages);
    let head = unique_lines(head_pages);
    let mut moved: Vec<MovedLine> = base
        .iter()
        .filter_map(|(line, &from)| {
            head.get(line).filter(|&&to| to != from).map(|&to| MovedLine {
                text: line.clone(),
                from_page: from,
                to_page: to,
            })
        })
        .collect();
    moved.sort_by(|a, b| (a.from_page, a.to_page, &a.text).cmp(&(b.from_page, b.to_page, &b.text)));
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_lines_that_moved_page() {
        let base = vec!["Invoice\nItem 44\nItem 45".to_string(), "Total".to_string()];
        let head = vec!["Invoice\nItem 44".to_string(), "Item 45\nTotal".to_string()];
        assert_eq!(moved_lines(&base, &head), vec![MovedLine { text: "Item 45".into(), from_page: 0, to_page: 1 }]);
    }

    #[test]
    fn page_diff_shows_changes() {
        let d = page_diff("a\nb\nc\n", "a\nB\nc\n", 1);
        let tagged: Vec<(&str, &str, Option<usize>, Option<usize>)> =
            d.iter().map(|l| (l.tag.as_str(), l.text.as_str(), l.base_line, l.head_line)).collect();
        assert!(tagged.contains(&("-", "b", Some(2), None)));
        assert!(tagged.contains(&("+", "B", None, Some(2))));
        assert!(tagged.contains(&(" ", "c", Some(3), Some(3))));
    }
}
