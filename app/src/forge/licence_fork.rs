//! The open-source note for a fork with no licence file of its own (sc-12057).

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
    let branch = repo["default_branch"].as_str().map_or(String::new(), |b| format!(" ({b})"));
    let note = format!(
        "Its repository is a fork of {parent}, which is {licence}, but the fork's branch{branch} has no licence file. \
         Copy {parent}'s licence file into it."
    );
    Some(Status { repository_public: true, open_source: false, note })
}
