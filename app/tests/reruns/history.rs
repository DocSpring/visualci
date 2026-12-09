//! The history a run's build is sent, as the CLI sends it: its branch's earlier commits, newest first, then main's `c0`.
//! A branch's previous build counts only when it's in that history (a pre-rebase build isn't).

use super::*;

/// A new build's fields for the run: its commit, branch, suite, nonce and history.
pub(super) async fn params(run: &Run<'_>) -> Value {
    let (branch, commit) = (run.branch, run.commit);
    let earlier: Vec<String> = db::query!(
        "SELECT commit_sha FROM builds WHERE branch = {branch} AND commit_sha <> {commit} AND commit_sha <> 'c0' \
         GROUP BY commit_sha ORDER BY max(id) DESC"
    )
    .select()
    .await
    .expect("the branch's commits")
    .into_iter()
    .map(|r| r.try_get::<String>("commit_sha").expect("a commit"))
    .collect();
    let parents: Vec<String> = earlier.into_iter().chain(std::iter::once("c0".to_string())).collect();
    json!({ "commit": commit, "branch": branch, "parent_commits": parents, "name": run.name, "nonce": run.nonce })
}
