//! Answers that fit an agent's context. Claude Code refuses an MCP result over 25,000 tokens (its
//! `MAX_MCP_OUTPUT_TOKENS`) and tells the agent only that it was too long: between 5 and 9 Dec 2026 agents hit that a
//! dozen times on get_build, get_snapshot, get_project and get_organization, at up to 181,571 characters. This
//! server's JSON (ids, links, hashes) runs about 2.4 characters a token (a 58,988-character get_build was refused), so
//! a long list stops where the answer would pass [`BUDGET`] characters, and the answer says what it left out and how
//! to get it.

use serde_json::{Value, json};

/// The most characters an answer's JSON takes, with room to spare under 25,000 tokens.
pub const BUDGET: usize = 40_000;

/// Characters of `v` as sent: compact JSON (structured answers) or pretty (get_snapshot's text).
fn size(v: &Value, pretty: bool) -> usize {
    if pretty { serde_json::to_string_pretty(v).map_or(0, |s| s.len()) } else { v.to_string().len() }
}

/// How many of `items`, from the first, fit in `room` characters: at least one, so paging always moves on.
pub fn fitting(items: &[Value], room: usize) -> usize {
    let mut used = 2;
    for (i, item) in items.iter().enumerate() {
        used += size(item, false) + 1;
        if used > room {
            return i.max(1);
        }
    }
    items.len()
}

/// Room for a list in `answer` (the rest of the answer, with the list still out of it).
pub fn room(answer: &Value) -> usize {
    BUDGET.saturating_sub(size(answer, false))
}

/// Positions as ranges: `1-2, 4, 6-9`.
fn ranges(positions: &[i32]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < positions.len() {
        let start = positions[i];
        while i + 1 < positions.len() && positions[i + 1] == positions[i] + 1 {
            i += 1;
        }
        out.push(if positions[i] == start { start.to_string() } else { format!("{start}-{}", positions[i]) });
        i += 1;
    }
    out.join(", ")
}

/// Characters a page takes in get_snapshot's pretty JSON, indented two levels inside the answer, with its separator.
fn page_size(page: &Value) -> usize {
    let text = serde_json::to_string_pretty(page).unwrap_or_default();
    text.len() + 4 * (text.matches('\n').count() + 1) + 2
}

/// get_snapshot's answer (pretty JSON) cut to fit. Unchanged pages nobody asked for go first, counted in
/// `unchanged_pages` as ranges of positions; then, if that isn't enough, the last of the other pages, named in
/// `pages_left_out` with the call that gives them. Never the pages `wanted` (named in `pages`, or whose images come).
pub fn snapshot_pages(header: &mut Value, wanted: &[i32], max_pages: usize) {
    let total = size(header, true);
    if total <= BUDGET {
        return;
    }
    let Some(pages) = header["pages"].as_array().cloned() else { return };
    let position = |p: &Value| p["position"].as_i64().unwrap_or_default() as i32;
    let unchanged = |p: &Value| p["state"] == "unchanged" && !wanted.contains(&position(p));
    let mut over = total - BUDGET;
    let mut kept: Vec<Value> = Vec::new();
    let mut collapsed = Vec::new();
    for p in pages {
        if unchanged(&p) {
            over = over.saturating_sub(page_size(&p));
            collapsed.push(position(&p));
        } else {
            kept.push(p);
        }
    }
    if !collapsed.is_empty() {
        header["unchanged_pages"] = json!(ranges(&collapsed));
    }
    let mut left_out: Vec<i32> = Vec::new();
    loop {
        // The estimate first, then the answer's real size, so it ends within the budget
        if over == 0 {
            finish(header, &kept, &left_out, max_pages);
            over = size(header, true).saturating_sub(BUDGET);
            if over == 0 {
                return;
            }
        }
        let Some(i) = kept.iter().rposition(|p| !wanted.contains(&position(p))) else { break };
        let p = kept.remove(i);
        over = over.saturating_sub(page_size(&p));
        left_out.push(position(&p));
    }
    finish(header, &kept, &left_out, max_pages);
}

/// get_snapshot's `pages` as cut, and the pages left out named with the call that gives them.
fn finish(header: &mut Value, kept: &[Value], left_out: &[i32], max_pages: usize) {
    header["pages"] = json!(kept);
    if left_out.is_empty() {
        return;
    }
    let mut left_out = left_out.to_vec();
    left_out.sort_unstable();
    let next: Vec<i32> = left_out.iter().take(max_pages).copied().collect();
    header["pages_note"] = json!(format!(
        "So this answer fits your context, {} page(s) aren't listed (pages_left_out, by position). Call get_snapshot \
         again with pages: {next:?} (images: \"none\" for no images) for the next ones, at most {max_pages} at a time.",
        left_out.len()
    ));
    header["pages_left_out"] = json!(left_out);
}

/// get_project's answer cut to fit: the gallery's list stops, and its manifest (`manifest_url`) has every item.
pub fn gallery(answer: &mut Value) {
    if size(answer, false) <= BUDGET {
        return;
    }
    let Some(items) = answer["gallery"]["items"].as_array().cloned() else { return };
    answer["gallery"]["items"] = json!([]);
    let total = items.len();
    answer["gallery"]["items_listed"] = json!(format!("1 to {total} of {total}"));
    answer["gallery"]["items_note"] =
        json!("So this answer fits your context, the list stops here: manifest_url lists every item with its URL.");
    let n = fitting(&items, room(answer));
    answer["gallery"]["items_listed"] = json!(format!("1 to {n} of {total}"));
    answer["gallery"]["items"] = json!(items[..n]);
}

/// get_organization's answer cut to fit: each project's last build in short, then, if that isn't enough, the list
/// stops and names the projects left out.
pub fn organization(answer: &mut Value) {
    if size(answer, false) <= BUDGET {
        return;
    }
    let Some(mut projects) = answer["projects"].as_array().cloned() else { return };
    let keep =
        ["number", "name", "branch", "commit", "state", "result", "conclusion", "review_state", "url", "created_at"];
    for p in &mut projects {
        if let Some(b) = p["last_build"].as_object_mut() {
            b.retain(|k, _| keep.contains(&k.as_str()));
        }
    }
    answer["projects"] = json!([]);
    answer["projects_note"] = json!(
        "So this answer fits your context, each project's last_build is in short: get_build or list_builds has the rest."
    );
    let names: Vec<Value> = projects.iter().map(|p| p["project"].clone()).collect();
    // Room for the names of any left out, which come with the list
    let n = fitting(&projects, room(answer).saturating_sub(size(&json!(names), false) + 200));
    if n < projects.len() {
        answer["projects_left_out"] = json!(names[n..]);
        answer["projects_note"] = json!(format!(
            "So this answer fits your context, it lists {n} of {} projects, each last_build in short \
             (projects_left_out names the rest: get_project and list_builds give them).",
            projects.len()
        ));
    }
    answer["projects"] = json!(projects[..n]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(position: i32, state: &str) -> Value {
        json!({
            "position": position, "page": position, "op": "equal", "state": state, "changed_pixels": 10,
            "text_diff": vec!["  a line of the page's text that runs on for a while"; 20],
            "embed_url": { "base": "https://x/".repeat(30), "head": "https://x/".repeat(30), "diff": null },
            "regions": [], "images_included": false,
        })
    }

    #[test]
    fn a_short_answer_is_left_as_it_is() {
        let mut header = json!({ "pages": [page(1, "changed"), page(2, "unchanged")] });
        let before = header.clone();
        snapshot_pages(&mut header, &[], 6);
        let mut org = json!({ "projects": [{ "project": "a/b", "last_build": { "number": 1, "reviews": [] } }] });
        let org_before = org.clone();
        organization(&mut org);
        assert_eq!((header, org), (before, org_before));
    }

    #[test]
    fn a_long_documents_unchanged_pages_collapse_first_and_changed_ones_left_out_are_named() {
        let mut pages: Vec<Value> = (1..=150).map(|i| page(i, "unchanged")).collect();
        for i in [3, 140, 145] {
            pages[i as usize - 1]["state"] = json!("changed");
        }
        let mut header = json!({ "name": "manual", "pages": pages });
        snapshot_pages(&mut header, &[3, 150], 6);
        assert!(size(&header, true) <= BUDGET, "{}", size(&header, true));
        let listed: Vec<i64> =
            header["pages"].as_array().unwrap().iter().map(|p| p["position"].as_i64().unwrap()).collect();
        assert_eq!(listed, [3, 140, 145, 150], "the changed pages and the ones asked for, in full");
        assert_eq!(header["unchanged_pages"], "1-2, 4-139, 141-144, 146-149");
        assert!(header.get("pages_left_out").is_none(), "{}", header["pages_note"]);

        let changed: Vec<Value> = (1..=150).map(|i| page(i, "changed")).collect();
        let mut header = json!({ "pages": changed });
        snapshot_pages(&mut header, &[1, 2], 6);
        assert!(size(&header, true) <= BUDGET, "{}", size(&header, true));
        let left_out = header["pages_left_out"].as_array().unwrap();
        assert_eq!(left_out.last(), Some(&json!(150)));
        assert!(!left_out.contains(&json!(1)) && !left_out.contains(&json!(2)));
        let listed = header["pages"].as_array().unwrap().len();
        assert_eq!(listed + left_out.len(), 150);
        let first = left_out[0].as_i64().unwrap();
        assert_eq!(first, listed as i64 + 1, "the list stops, and the rest are named in order");
        assert!(
            header["pages_note"].as_str().unwrap().contains(&format!("pages: [{first}, ")),
            "{}",
            header["pages_note"]
        );
    }

    #[test]
    fn a_long_gallery_stops_and_points_at_its_manifest() {
        let items: Vec<Value> =
            (0..2000).map(|i| json!({ "name": format!("screen {i}"), "url": "https://g/".repeat(8) })).collect();
        let mut answer = json!({ "project": "a/b", "gallery": { "manifest_url": "https://m", "items": items } });
        gallery(&mut answer);
        assert!(size(&answer, false) <= BUDGET);
        let listed = answer["gallery"]["items"].as_array().unwrap().len();
        assert_eq!(answer["gallery"]["items_listed"], format!("1 to {listed} of 2000"));
        assert!(answer["gallery"]["items_note"].as_str().unwrap().contains("manifest_url"));
    }

    #[test]
    fn a_big_organization_shortens_each_last_build_then_names_the_projects_it_leaves_out() {
        let project = |i: usize| {
            json!({ "project": format!("org/p{i}"), "name": format!("P{i}"), "last_build": {
                "number": 1, "state": "completed", "url": "https://b", "reviews": vec!["a long review entry"; 30],
            }})
        };
        let mut some = json!({ "org": "org", "projects": (0..60).map(project).collect::<Vec<_>>() });
        organization(&mut some);
        assert!(size(&some, false) <= BUDGET);
        assert_eq!(some["projects"].as_array().unwrap().len(), 60);
        assert!(some["projects"][0]["last_build"].get("reviews").is_none());
        assert_eq!(some["projects"][0]["last_build"]["number"], 1);

        let mut many = json!({ "org": "org", "projects": (0..2000).map(project).collect::<Vec<_>>() });
        organization(&mut many);
        assert!(size(&many, false) <= BUDGET, "{}", size(&many, false));
        let listed = many["projects"].as_array().unwrap().len();
        assert_eq!(many["projects_left_out"].as_array().unwrap().len(), 2000 - listed);
        assert_eq!(many["projects_left_out"][0], format!("org/p{listed}"));
    }

    #[test]
    fn a_list_always_moves_on_by_one() {
        assert_eq!(ranges(&[1, 2, 4, 6, 7, 8]), "1-2, 4, 6-8");
        let items = vec![json!("x".repeat(100))];
        assert_eq!(fitting(&items, 10), 1);
        assert_eq!(fitting(&[json!(1), json!(2)], 1_000), 2);
    }
}
