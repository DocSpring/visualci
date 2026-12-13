//! When each tool of `/mcp` arrived, for `whoami`. An MCP client fetches the tool list once, when it connects: an
//! agent session that's been running for days doesn't see tools added since (sc-12161). A client that listens
//! (`subscriptions/listen`, `super::listen`) is told after a deploy; for one that doesn't, `whoami` names the newest
//! tools, and those the agent's list lacks, so it can reconnect.
//!
//! A new tool goes at the end, with the day it merged: the test below fails until it's here.

/// Every tool, oldest first, with the day it was added (`YYYY-MM-DD`). Before 3 Dec 2026 they all came with the server.
pub(super) const ADDED: &[(&str, &str)] = &[
    ("contact_sheet", "2026-12-03"),
    ("create_build", "2026-12-03"),
    ("create_organization", "2026-12-03"),
    ("create_project", "2026-12-03"),
    ("create_project_token", "2026-12-03"),
    ("delete_comment", "2026-12-03"),
    ("delete_project_token", "2026-12-03"),
    ("download_build", "2026-12-03"),
    ("finalize_build", "2026-12-03"),
    ("get_build", "2026-12-03"),
    ("get_organization", "2026-12-03"),
    ("get_pr_changeset", "2026-12-03"),
    ("get_project", "2026-12-03"),
    ("get_skill", "2026-12-03"),
    ("get_snapshot", "2026-12-03"),
    ("invite_member", "2026-12-03"),
    ("list_builds", "2026-12-03"),
    ("list_comments", "2026-12-03"),
    ("list_organizations", "2026-12-03"),
    ("post_comment", "2026-12-03"),
    ("resolve_comment", "2026-12-03"),
    ("review", "2026-12-03"),
    ("review_page", "2026-12-03"),
    ("snapshot_history", "2026-12-03"),
    ("support_send", "2026-12-03"),
    ("update_comment", "2026-12-03"),
    ("update_project", "2026-12-03"),
    ("upload_snapshots", "2026-12-03"),
    ("whoami", "2026-12-03"),
    ("delete_project", "2026-12-05"),
    ("update_organization", "2026-12-06"),
    ("list_page_exceptions", "2026-12-08"),
    ("remove_page_exception", "2026-12-08"),
    ("retry_failed", "2026-12-08"),
    ("check_config", "2026-12-09"),
    ("recompare_build", "2026-12-13"),
];

/// How many of the newest tools `whoami` names.
const NEWEST: usize = 5;

/// What `whoami` says about the server's tools; with `known` (the names the client lists, bare or prefixed like
/// `mcp__visualci__get_build`), which it lacks.
pub(super) fn report(known: Option<&[String]>) -> serde_json::Value {
    let newest: Vec<serde_json::Value> = ADDED
        .iter()
        .rev()
        .take(NEWEST)
        .map(|(name, added)| serde_json::json!({ "name": name, "added": added }))
        .collect();
    let mut out = serde_json::json!({ "count": ADDED.len(), "newest": newest });
    let reconnect = "Your MCP client fetched its tool list before these were added. Reconnect the VisualCI MCP server \
                     to get them (Claude Code: /mcp, then Reconnect), or start a new session. Until then, the CLI \
                     calls any of them: visualci build tool <name> '<json>'.";
    match known {
        Some(known) => {
            let missing: Vec<&str> = ADDED
                .iter()
                .map(|(n, _)| *n)
                .filter(|n| !known.iter().any(|k| k == n || k.ends_with(&format!("__{n}"))))
                .collect();
            if !missing.is_empty() {
                out["missing"] = serde_json::json!(missing);
                out["reconnect"] = serde_json::json!(reconnect);
            }
        }
        None => {
            out["note"] = serde_json::json!(
                "If your tool list lacks any of `newest`, your MCP client fetched it before they were added: reconnect \
                 the VisualCI MCP server (Claude Code: /mcp, then Reconnect). Pass `tools` to have them named."
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_is_dated_once_oldest_first() {
        let mut served: Vec<String> =
            super::super::VisualCi::new().tool_router.list_all().into_iter().map(|t| t.name.to_string()).collect();
        let mut dated: Vec<String> = ADDED.iter().map(|(n, _)| (*n).to_string()).collect();
        served.sort();
        dated.sort();
        assert_eq!(served, dated, "add each new tool to ADDED, with the day it merged");
        assert!(ADDED.windows(2).all(|w| w[0].1 <= w[1].1), "ADDED is oldest first");
    }

    #[test]
    fn a_client_list_without_the_newest_tools_is_told_to_reconnect() {
        let all: Vec<String> = ADDED.iter().map(|(n, _)| format!("mcp__visualci__{n}")).collect();
        assert!(report(Some(&all)).get("missing").is_none());
        let old: Vec<String> = all.iter().filter(|n| !n.ends_with("retry_failed")).cloned().collect();
        let answer = report(Some(&old));
        assert_eq!(answer["missing"], serde_json::json!(["retry_failed"]));
        assert!(answer["reconnect"].as_str().is_some());
        assert_eq!(report(None)["count"], ADDED.len());
    }
}
