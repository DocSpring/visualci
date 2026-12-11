//! Builds of a GitHub merge queue's commits. A merge group's commit is the base branch with one or more queued pull
//! requests applied, on a branch of its own (`gh-readonly-queue/main/pr-490-<base commit>`, named after its newest pull
//! request), and its parent is the previous entry's commit (or the base branch's). Its build compares with the base
//! branch, so it shows every queued pull request's change again: each was reviewed on its pull request, and the queue
//! would wait for a second review of each. Instead the build carries the approvals its pull requests' builds made, as a
//! rebased branch carries its own (`carried_approvals`): the same content, approved, still standing. A change no pull
//! request approved as it is here (two queued pull requests that change the same screenshot, say) waits for review.

use laravel::db;

use crate::models::Build;

/// The pull request a merge queue branch was made for: `gh-readonly-queue/<base>/pr-<number>-<40 hex digits>`.
#[must_use]
pub fn queued_pr(branch: &str) -> Option<i32> {
    let rest = branch.strip_prefix("gh-readonly-queue/")?;
    let (_, entry) = rest.rsplit_once("/pr-")?;
    let (number, sha) = entry.split_once('-')?;
    (sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())).then_some(())?;
    number.parse().ok().filter(|n| *n > 0)
}

/// The branch a merge queue merges into, from its branch's name (`gh-readonly-queue/<base>/pr-…`): the CLI sends no
/// base branch for a merge group's run.
#[must_use]
pub fn queue_base(branch: &str) -> Option<&str> {
    queued_pr(branch)?;
    branch.strip_prefix("gh-readonly-queue/")?.rsplit_once("/pr-").map(|(base, _)| base)
}

/// The branches whose approvals a build carries: its own, and for a merge queue build each queued pull request's head
/// branch and the earlier entries' queue branches of its group. The earlier entries are found one at a time through
/// each entry's direct parent commit, up to GitHub's 100 entries, and the walk stops at the group's base: a commit with
/// no queue build, or an entry that has already merged (main sits at the previous group's last commit, and that group's
/// pull requests are no part of this one).
///
/// # Errors
/// On a database error.
pub async fn source_branches(build: &Build) -> laravel::Result<Vec<String>> {
    let mut branches = vec![build.branch.clone()];
    let Some(first) = queued_pr(&build.branch) else { return Ok(branches) };
    let project_id = build.project_id;
    let mut prs = vec![first];
    let mut parent = build.parent_commits.0.first().cloned();
    for _ in 0..100 {
        let Some(commit) = parent.take() else { break };
        let earlier = Build::query()
            .filter(
                Build::project_id.eq(project_id)
                    & Build::commit_sha.eq(commit.clone())
                    & Build::branch.starts_with("gh-readonly-queue/"),
            )
            .order_by(Build::id.desc())
            .first()
            .await?;
        let Some(earlier) = earlier else { break };
        let Some(pr) = queued_pr(&earlier.branch).filter(|pr| !prs.contains(pr)) else { break };
        if merged(project_id, &commit, pr).await? {
            break;
        }
        prs.push(pr);
        if !branches.contains(&earlier.branch) {
            branches.push(earlier.branch.clone());
        }
        parent = earlier.parent_commits.0.first().cloned();
    }
    for pr in prs {
        if let Some(head) = head_branch(project_id, pr).await?.filter(|h| !branches.contains(h)) {
            branches.push(head);
        }
    }
    Ok(branches)
}

/// A pull request's head branch, from its newest CI build.
pub(super) async fn head_branch(project_id: i64, pr: i32) -> laravel::Result<Option<String>> {
    db::query!(
        "SELECT branch FROM builds WHERE project_id = {project_id} AND pr_number = {pr} AND mode = 'ci' \
           AND branch NOT LIKE 'gh-readonly-queue/%' ORDER BY id DESC LIMIT 1"
    )
    .scalar()
    .await
}

/// Whether a queue entry has already reached its base branch: a merge recorded at its commit or for its pull request's
/// head branch, or a build of the base branch (not a queue's) at its commit.
pub(crate) async fn merged(project_id: i64, commit: &str, pr: i32) -> laravel::Result<bool> {
    let head = head_branch(project_id, pr).await?.unwrap_or_default();
    let found: Option<i32> = db::query!(
        "SELECT 1 WHERE EXISTS (SELECT 1 FROM merges WHERE project_id = {project_id} \
             AND (merge_commit = {commit} OR head_branch = {head})) \
           OR EXISTS (SELECT 1 FROM builds WHERE project_id = {project_id} AND commit_sha = {commit} \
             AND mode = 'ci' AND pr_number IS NULL AND branch NOT LIKE 'gh-readonly-queue/%')"
    )
    .scalar()
    .await?;
    Ok(found.is_some())
}

#[cfg(test)]
mod tests {
    use super::{queue_base, queued_pr};

    #[test]
    fn reads_the_pull_request_from_a_merge_queue_branch() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(queued_pr(&format!("gh-readonly-queue/main/pr-490-{sha}")), Some(490));
        assert_eq!(queued_pr(&format!("gh-readonly-queue/release/v2/pr-7-{sha}")), Some(7));
        assert_eq!(queued_pr("gh-readonly-queue/main/pr-490-abc"), None);
        assert_eq!(queued_pr(&format!("feature/pr-490-{sha}")), None);
        assert_eq!(queued_pr("main"), None);
        assert_eq!(queue_base(&format!("gh-readonly-queue/main/pr-490-{sha}")), Some("main"));
        assert_eq!(queue_base(&format!("gh-readonly-queue/release/v2/pr-7-{sha}")), Some("release/v2"));
        assert_eq!(queue_base("main"), None);
    }
}
