//! What VisualCI tells people about a project's open source status: the note for a fork with no licence file of its own
//! (sc-12057), and the billing page's notice when a project stops counting as open source.

use super::open_source::{Read, Status};
use serde_json::Value;

/// For a fork with no licence file of its own (`file` is none) whose parent has one GitHub names: say where the
/// licence is, so the fix is plain. The project still counts as open source only by its own licence, so it isn't.
#[must_use]
pub fn status(repo: &Value, file: Option<&Read>) -> Option<Status> {
    if file.is_some() || repo["fork"] != true {
        return None;
    }
    let parent = repo["parent"]["full_name"].as_str()?;
    let licence = repo["parent"]["license"]["spdx_id"].as_str().filter(|l| *l != "NOASSERTION")?;
    let note = match repo["default_branch"].as_str() {
        Some(b) => format!(
            "{parent} is {licence}, but this fork's {b} branch has no licence file. Add {parent}'s licence file to {b}."
        ),
        None => format!(
            "{parent} is {licence}, but this fork has no licence file. Add {parent}'s licence file to the fork."
        ),
    };
    Some(Status { repository_public: true, open_source: false, note })
}

/// The billing page's notice (`organizations.billing_problem`) when the project `slug` stops counting as open source
/// for the reason `note`
#[must_use]
pub fn lost(slug: &str, note: &str) -> String {
    format!("{slug} is no longer an open source project: {note} Its builds use the plan's credits from now on.")
}
