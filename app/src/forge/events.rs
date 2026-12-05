//! What a forge's webhook tells the domain (sc-8900, the seam with visualci features): one event per linked project,
//! dispatched by `forge::webhooks`, with the domain's listeners doing the work. Every event may arrive twice (a forge
//! retries a delivery), so listeners must be idempotent.

use serde::{Deserialize, Serialize};

/// A pull request merged: its approvals become the base branch's at the merge commit (`baselines::record_merge`).
#[derive(laravel::event::Event, Clone, Debug, Serialize, Deserialize)]
pub struct PullRequestMerged {
    pub project_id: i64,
    pub head: String,
    pub base: String,
    pub merge_commit: String,
    /// The pull request's head commit when it merged: its last commit, whose builds stand for what it merged. Absent
    /// from an event queued before it was recorded.
    #[serde(default)]
    pub head_sha: Option<String>,
}

/// A pull request closed without merging (`why` "pull_request"), or its branch deleted ("branch_deleted"): the
/// branch's builds waiting for review stop waiting.
#[derive(laravel::event::Event, Clone, Debug, Serialize, Deserialize)]
pub struct BranchClosed {
    pub project_id: i64,
    pub branch: String,
    pub why: String,
}

/// A closed pull request reopened: its branch's newest closed build waits for review again.
#[derive(laravel::event::Event, Clone, Debug, Serialize, Deserialize)]
pub struct BranchReopened {
    pub project_id: i64,
    pub branch: String,
}

/// The repository was made private (`private`), or public or edited: the project's open source status is checked
/// again (when private, GitHub's word is enough).
#[derive(laravel::event::Event, Clone, Debug, Serialize, Deserialize)]
pub struct RepositoryVisibilityChanged {
    pub project_id: i64,
    pub private: bool,
}
