//! A merge queue build's text snapshot settled by composition ([`super::composition`] for images). Two pull requests
//! that changed different parts of one JSON file (a tool each in an MCP tool list) leave the queue build a file that
//! neither approved as it is: each approved its own hunks, over a base without the other's. Queue build #5070 waited
//! for a person over two such files, 10 Dec 2026.
//!
//! The snapshot settles when its head is exactly its base with every approved part's hunks applied. Each hunk (its
//! changed lines with 3 lines of context, as a unified diff has them) is found in the base by content, wherever the
//! base branch moved it, and at one place only. No two pull requests' hunks overlap or touch. Applying them all gives
//! the head byte for byte, so nothing unapproved is in it. Anything else (a hunk found twice or not at all, the same or
//! neighbouring lines changed by two pull requests, a line nobody approved) waits for a person.

use similar::TextDiff;

/// Lines of context each hunk is found by.
const CONTEXT: usize = 3;
/// At most this many ways of picking one part per pull request are tried.
const MAX_CHOICES: usize = 16;

/// An approved change of the snapshot: its pull request, and the base and head text it was approved with.
pub(super) struct TextPart<'a> {
    pub(super) pr: i32,
    pub(super) base: &'a str,
    pub(super) head: &'a str,
}

/// A hunk found in the queue build's base: the lines it replaces there, and what with.
struct Placed<'a> {
    pr: i32,
    start: usize,
    end: usize,
    new: Vec<&'a str>,
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// The part's hunks, each placed where it is in `base`, or `None` when one is found nowhere or at more than one place.
fn place<'a>(base: &[&str], part: &TextPart<'a>) -> Option<Vec<Placed<'a>>> {
    let (old, new) = (lines(part.base), lines(part.head));
    let diff = TextDiff::from_slices(&old, &new);
    let groups = diff.grouped_ops(CONTEXT);
    if groups.is_empty() {
        return None;
    }
    let mut placed = Vec::new();
    for group in groups {
        let (first, last) = (group.first()?, group.last()?);
        let (old_range, new_range) =
            (first.old_range().start..last.old_range().end, first.new_range().start..last.new_range().end);
        let find = &old[old_range];
        // An insertion into an empty file has nothing to be found by
        if find.is_empty() || find.len() > base.len() {
            return None;
        }
        let mut at = (0..=base.len() - find.len()).filter(|&i| base[i..i + find.len()] == *find);
        let (Some(start), None) = (at.next(), at.next()) else { return None };
        placed.push(Placed { pr: part.pr, start, end: start + find.len(), new: new[new_range].to_vec() });
    }
    Some(placed)
}

/// Whether `head` is `base` with every one of `parts`' hunks applied, each once, none overlapping or touching another
/// pull request's (or overlapping its own).
fn applies(base: &str, head: &str, parts: &[&TextPart<'_>]) -> bool {
    let base_lines = lines(base);
    let mut hunks = Vec::new();
    for part in parts {
        let Some(placed) = place(&base_lines, part) else { return false };
        hunks.extend(placed);
    }
    hunks.sort_by_key(|h| h.start);
    if hunks.windows(2).any(|w| w[0].end > w[1].start || (w[0].end == w[1].start && w[0].pr != w[1].pr)) {
        return false;
    }
    let mut out = String::with_capacity(head.len());
    let mut at = 0;
    for h in &hunks {
        out.extend(base_lines[at..h.start].iter().copied());
        out.extend(h.new.iter().copied());
        at = h.end;
    }
    out.extend(base_lines[at..].iter().copied());
    out == head
}

/// Which of `parts` (one per pull request) the change from `base` to `head` is exactly made of, or `None`. Every pull
/// request among `parts` must have one part in it: a change left out is a conflict a person looks at.
pub(super) fn compose<'p>(base: &str, head: &str, parts: &'p [TextPart<'p>]) -> Option<Vec<&'p TextPart<'p>>> {
    if base == head {
        return None;
    }
    let mut prs: Vec<i32> = parts.iter().map(|p| p.pr).collect();
    prs.sort_unstable();
    prs.dedup();
    let options: Vec<Vec<&TextPart<'_>>> =
        prs.iter().map(|pr| parts.iter().filter(|p| p.pr == *pr).collect()).collect();
    let choices = options.iter().try_fold(1_usize, |n, o| n.checked_mul(o.len()))?;
    if choices == 0 || choices > MAX_CHOICES {
        return None;
    }
    for mut n in 0..choices {
        let mut pick = Vec::with_capacity(options.len());
        for o in &options {
            pick.push(o[n % o.len()]);
            n /= o.len();
        }
        if applies(base, head, &pick) {
            return Some(pick);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(tools: &[&str]) -> String {
        let mut s = String::from("{\n  \"tools\": [\n");
        for (i, t) in tools.iter().enumerate() {
            let comma = if i + 1 < tools.len() { "," } else { "" };
            s.push_str(&format!("    {{\n      \"name\": \"{t}\",\n      \"size\": 1\n    }}{comma}\n"));
        }
        s.push_str("  ]\n}\n");
        s
    }

    fn part<'a>(pr: i32, base: &'a str, head: &'a str) -> TextPart<'a> {
        TextPart { pr, base, head }
    }

    const NAMES: [&str; 12] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];

    fn renamed(at: &[(usize, &'static str)]) -> String {
        let mut names = NAMES.to_vec();
        for &(i, n) in at {
            names[i] = n;
        }
        list(&names)
    }

    #[test]
    fn two_prs_editing_different_parts_of_one_json_settle() {
        let main = list(&NAMES);
        let (one, two) = (renamed(&[(1, "b2")]), renamed(&[(10, "k2")]));
        let queued = renamed(&[(1, "b2"), (10, "k2")]);
        let parts = [part(1, &main, &one), part(2, &main, &two)];
        assert_eq!(compose(&main, &queued, &parts).map(|p| p.len()), Some(2));
        // The queue build after the first merged: its base has the first's change, and the second's applies over it
        assert!(compose(&one, &queued, &parts[1..]).is_some());
    }

    #[test]
    fn two_prs_changing_the_same_lines_wait() {
        let main = list(&NAMES);
        let (one, two) = (renamed(&[(5, "f2")]), renamed(&[(5, "f3")]));
        assert!(compose(&one, &two, &[part(2, &main, &two)]).is_none());
        // Lines next to each other: their hunks touch
        let (three, both) = (renamed(&[(6, "g2")]), renamed(&[(5, "f2"), (6, "g2")]));
        assert!(compose(&main, &both, &[part(1, &main, &one), part(3, &main, &three)]).is_none());
    }

    #[test]
    fn an_approved_hunk_plus_an_unapproved_line_waits() {
        let main = list(&NAMES);
        let one = renamed(&[(1, "b2")]);
        let more = renamed(&[(1, "b2"), (9, "j2")]);
        assert!(compose(&main, &more, &[part(1, &main, &one)]).is_none());
        // Every pull request's change must be in it: one left out waits too
        let two = renamed(&[(10, "k2")]);
        assert!(compose(&main, &one, &[part(1, &main, &one), part(2, &main, &two)]).is_none());
    }

    #[test]
    fn a_hunk_its_context_finds_twice_waits() {
        let base = "x\nx\nx\nx\ny\nx\nx\nx\nx\ny\nx\nx\nx\nx\n";
        let changed = "x\nx\nx\nx\ny\nx\nx\nx\nx\nz\nx\nx\nx\nx\n";
        // In the part's own file the change is found once; in a base with the block repeated, twice
        let repeated = format!("{base}{base}");
        let head = format!("{base}{changed}");
        assert!(compose(&repeated, &head, &[part(1, base, changed)]).is_none());
    }

    #[test]
    fn a_hunk_the_base_moved_is_found_where_it_is_now() {
        let main = list(&NAMES);
        let mut longer = NAMES.to_vec();
        longer.insert(0, "first");
        let moved = list(&longer);
        longer[11] = "k2";
        let queued = list(&longer);
        assert!(compose(&moved, &queued, &[part(2, &main, &renamed(&[(10, "k2")]))]).is_some());
    }
}
