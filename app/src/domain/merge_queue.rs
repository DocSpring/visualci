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

/// The branches whose approvals a build carries: its own, and for a merge queue build each queued pull request's head
/// branch, its own and the earlier entries' of its group (found through its parent commits' merge queue builds, up to
/// GitHub's 100 entries).
///
/// # Errors
/// On a database error.
pub async fn source_branches(build: &Build) -> laravel::Result<Vec<String>> {
    let mut branches = vec![build.branch.clone()];
    let Some(first) = queued_pr(&build.branch) else { return Ok(branches) };
    let project_id = build.project_id;
    let (mut prs, mut parents) = (vec![first], build.parent_commits.0.clone());
    for _ in 0..100 {
        if parents.is_empty() {
            break;
        }
        let earlier = Build::query()
            .filter(
                Build::project_id.eq(project_id)
                    & Build::commit_sha.is_in(parents.clone())
                    & Build::branch.starts_with("gh-readonly-queue/"),
            )
            .order_by(Build::id.desc())
            .first()
            .await?;
        let Some(earlier) = earlier else { break };
        let Some(pr) = queued_pr(&earlier.branch).filter(|pr| !prs.contains(pr)) else { break };
        prs.push(pr);
        parents = earlier.parent_commits.0;
    }
    for pr in prs {
        let head: Option<String> = db::query!(
            "SELECT branch FROM builds WHERE project_id = {project_id} AND pr_number = {pr} AND mode = 'ci' \
               AND branch NOT LIKE 'gh-readonly-queue/%' ORDER BY id DESC LIMIT 1"
        )
        .scalar()
        .await?;
        if let Some(head) = head.filter(|h| !branches.contains(h)) {
            branches.push(head);
        }
    }
    Ok(branches)
}

#[cfg(test)]
mod tests {
    use super::queued_pr;

    #[test]
    fn reads_the_pull_request_from_a_merge_queue_branch() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(queued_pr(&format!("gh-readonly-queue/main/pr-490-{sha}")), Some(490));
        assert_eq!(queued_pr(&format!("gh-readonly-queue/release/v2/pr-7-{sha}")), Some(7));
        assert_eq!(queued_pr("gh-readonly-queue/main/pr-490-abc"), None);
        assert_eq!(queued_pr(&format!("feature/pr-490-{sha}")), None);
        assert_eq!(queued_pr("main"), None);
    }
}
