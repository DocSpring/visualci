//! The commit, branch and pull request of the current CI run, read from the CI provider's environment variables.
//!
//! `VISUALCI_COMMIT`, `VISUALCI_BRANCH` and `VISUALCI_PR` always win. Otherwise the provider is detected from the
//! variable it always sets, and only that provider's variables are read, so a stray `GIT_COMMIT` on another system
//! can't leak in. On pull requests the head commit and the branch's own name are preferred to the merge commit and
//! the target branch some providers report.

/// What the provider told us. Each field is `None` when it didn't say, and the caller falls back to git.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CiContext {
    pub provider: Option<&'static str>,
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub pr_number: Option<i32>,
}

/// Reads the context from an environment lookup (empty values count as unset) and a reader for files the provider
/// points at (GitHub's event payload).
pub fn detect(env: &dyn Fn(&str) -> Option<String>, read_file: &dyn Fn(&str) -> Option<String>) -> CiContext {
    let get = |k: &str| env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let first = |keys: &[&str]| keys.iter().find_map(|k| get(k));
    let pr = |keys: &[&str]| keys.iter().find_map(|k| get(k).and_then(|v| parse_pr(&v)));

    let mut ctx = if get("CIRCLECI").is_some() {
        CiContext {
            provider: Some("circleci"),
            commit: get("CIRCLE_SHA1"),
            branch: get("CIRCLE_BRANCH"),
            pr_number: get("CIRCLE_PULL_REQUEST").and_then(|u| u.rsplit('/').next().and_then(parse_pr)),
        }
    } else if get("GITHUB_ACTIONS").is_some() {
        github(&get, read_file)
    } else if get("BUILDKITE").is_some() {
        CiContext {
            provider: Some("buildkite"),
            // Buildkite sets the commit to "HEAD" on builds started without one.
            commit: get("BUILDKITE_COMMIT").filter(|c| c != "HEAD"),
            branch: get("BUILDKITE_BRANCH"),
            pr_number: pr(&["BUILDKITE_PULL_REQUEST"]),
        }
    } else if get("GITLAB_CI").is_some() {
        CiContext {
            provider: Some("gitlab"),
            // Merged results pipelines run on a merge commit; the source branch's commit is set alongside it.
            commit: first(&["CI_MERGE_REQUEST_SOURCE_BRANCH_SHA", "CI_COMMIT_SHA"]),
            branch: first(&["CI_MERGE_REQUEST_SOURCE_BRANCH_NAME", "CI_COMMIT_BRANCH", "CI_COMMIT_REF_NAME"]),
            pr_number: pr(&["CI_MERGE_REQUEST_IID"]),
        }
    } else if get("JENKINS_URL").is_some() || get("JENKINS_HOME").is_some() {
        CiContext {
            provider: Some("jenkins"),
            commit: get("GIT_COMMIT"),
            // Multibranch pull request jobs are named PR-12; CHANGE_BRANCH is the branch itself.
            branch: first(&["CHANGE_BRANCH", "BRANCH_NAME"])
                .or_else(|| get("GIT_BRANCH").map(|b| b.strip_prefix("origin/").map(str::to_string).unwrap_or(b))),
            pr_number: pr(&["CHANGE_ID"]),
        }
    } else if get("BITBUCKET_BUILD_NUMBER").is_some() {
        CiContext {
            provider: Some("bitbucket"),
            commit: get("BITBUCKET_COMMIT"),
            branch: get("BITBUCKET_BRANCH"),
            pr_number: pr(&["BITBUCKET_PR_ID"]),
        }
    } else if get("SEMAPHORE").is_some() {
        CiContext {
            provider: Some("semaphore"),
            // On pull requests SEMAPHORE_GIT_BRANCH is the target branch and SEMAPHORE_GIT_SHA its merge commit.
            commit: first(&["SEMAPHORE_GIT_PR_SHA", "SEMAPHORE_GIT_SHA"]),
            branch: first(&["SEMAPHORE_GIT_PR_BRANCH", "SEMAPHORE_GIT_BRANCH"]),
            pr_number: pr(&["SEMAPHORE_GIT_PR_NUMBER"]),
        }
    } else if get("TRAVIS").is_some() {
        CiContext {
            provider: Some("travis"),
            // On pull requests TRAVIS_BRANCH is the target branch and TRAVIS_COMMIT a merge commit.
            commit: first(&["TRAVIS_PULL_REQUEST_SHA", "TRAVIS_COMMIT"]),
            branch: first(&["TRAVIS_PULL_REQUEST_BRANCH", "TRAVIS_BRANCH"]),
            pr_number: pr(&["TRAVIS_PULL_REQUEST"]),
        }
    } else {
        CiContext::default()
    };

    if let Some(c) = get("VISUALCI_COMMIT") {
        ctx.commit = Some(c);
    }
    if let Some(b) = get("VISUALCI_BRANCH") {
        ctx.branch = Some(b);
    }
    if let Some(p) = get("VISUALCI_PR") {
        // An explicit value that isn't a number ("false") means no pull request.
        ctx.pr_number = parse_pr(&p);
    }
    ctx
}

fn github(get: &dyn Fn(&str) -> Option<String>, read_file: &dyn Fn(&str) -> Option<String>) -> CiContext {
    // On pull_request events GITHUB_SHA is a merge commit GitHub made; the event payload has the branch's own commit.
    let event: Option<serde_json::Value> =
        get("GITHUB_EVENT_PATH").and_then(|p| read_file(&p)).and_then(|s| serde_json::from_str(&s).ok());
    let pull = event.as_ref().and_then(|e| e.get("pull_request"));
    let head_sha = pull.and_then(|p| p["head"]["sha"].as_str()).map(str::to_string);
    let number = pull.and_then(|p| p["number"].as_i64()).and_then(|n| i32::try_from(n).ok()).or_else(|| {
        // refs/pull/12/merge
        get("GITHUB_REF")
            .and_then(|r| r.strip_prefix("refs/pull/").and_then(|r| r.split('/').next().and_then(parse_pr)))
    });
    CiContext {
        provider: Some("github"),
        commit: head_sha.or_else(|| get("GITHUB_SHA")),
        branch: get("GITHUB_HEAD_REF").or_else(|| get("GITHUB_REF_NAME")),
        pr_number: number,
    }
}

fn parse_pr(v: &str) -> Option<i32> {
    v.trim().parse::<i32>().ok().filter(|n| *n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn run(vars: &[(&str, &str)]) -> CiContext {
        run_with_files(vars, &[])
    }

    fn run_with_files(vars: &[(&str, &str)], files: &[(&str, &str)]) -> CiContext {
        let vars: HashMap<String, String> = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let files: HashMap<String, String> = files.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        detect(&|k| vars.get(k).cloned(), &|p| files.get(p).cloned())
    }

    fn ctx(provider: &'static str, commit: &str, branch: &str, pr: Option<i32>) -> CiContext {
        CiContext { provider: Some(provider), commit: Some(commit.into()), branch: Some(branch.into()), pr_number: pr }
    }

    #[test]
    fn nothing_outside_ci() {
        assert_eq!(run(&[("GIT_COMMIT", "abc"), ("BRANCH_NAME", "x")]), CiContext::default());
    }

    #[test]
    fn visualci_variables_win() {
        let c = run(&[
            ("CIRCLECI", "true"),
            ("CIRCLE_SHA1", "aaa"),
            ("CIRCLE_BRANCH", "main"),
            ("CIRCLE_PULL_REQUEST", "https://github.com/o/r/pull/4"),
            ("VISUALCI_COMMIT", "bbb"),
            ("VISUALCI_BRANCH", "feature"),
            ("VISUALCI_PR", "false"),
        ]);
        assert_eq!(c, ctx("circleci", "bbb", "feature", None));
        assert_eq!(run(&[("VISUALCI_PR", "9")]).pr_number, Some(9));
    }

    #[test]
    fn circleci() {
        let c = run(&[
            ("CIRCLECI", "true"),
            ("CIRCLE_SHA1", "aaa"),
            ("CIRCLE_BRANCH", "feature"),
            ("CIRCLE_PULL_REQUEST", "https://github.com/o/r/pull/42"),
        ]);
        assert_eq!(c, ctx("circleci", "aaa", "feature", Some(42)));
    }

    #[test]
    fn github_push() {
        let c = run(&[
            ("GITHUB_ACTIONS", "true"),
            ("GITHUB_SHA", "aaa"),
            ("GITHUB_REF", "refs/heads/main"),
            ("GITHUB_REF_NAME", "main"),
            ("GITHUB_HEAD_REF", ""),
        ]);
        assert_eq!(c, ctx("github", "aaa", "main", None));
    }

    #[test]
    fn github_pull_request_uses_the_head_commit() {
        let c = run_with_files(
            &[
                ("GITHUB_ACTIONS", "true"),
                ("GITHUB_SHA", "merge"),
                ("GITHUB_REF", "refs/pull/7/merge"),
                ("GITHUB_REF_NAME", "7/merge"),
                ("GITHUB_HEAD_REF", "feature"),
                ("GITHUB_EVENT_PATH", "/event.json"),
            ],
            &[("/event.json", r#"{"pull_request":{"number":7,"head":{"sha":"head"}}}"#)],
        );
        assert_eq!(c, ctx("github", "head", "feature", Some(7)));
    }

    #[test]
    fn github_pull_request_without_the_payload() {
        let c = run(&[
            ("GITHUB_ACTIONS", "true"),
            ("GITHUB_SHA", "merge"),
            ("GITHUB_REF", "refs/pull/7/merge"),
            ("GITHUB_HEAD_REF", "feature"),
        ]);
        assert_eq!(c, ctx("github", "merge", "feature", Some(7)));
    }

    #[test]
    fn buildkite() {
        let c = run(&[
            ("BUILDKITE", "true"),
            ("BUILDKITE_COMMIT", "aaa"),
            ("BUILDKITE_BRANCH", "feature"),
            ("BUILDKITE_PULL_REQUEST", "12"),
        ]);
        assert_eq!(c, ctx("buildkite", "aaa", "feature", Some(12)));
        let c = run(&[
            ("BUILDKITE", "true"),
            ("BUILDKITE_COMMIT", "HEAD"),
            ("BUILDKITE_BRANCH", "main"),
            ("BUILDKITE_PULL_REQUEST", "false"),
        ]);
        assert_eq!(c, CiContext { commit: None, ..ctx("buildkite", "", "main", None) });
    }

    #[test]
    fn gitlab() {
        let c = run(&[
            ("GITLAB_CI", "true"),
            ("CI_COMMIT_SHA", "aaa"),
            ("CI_COMMIT_REF_NAME", "main"),
            ("CI_COMMIT_BRANCH", "main"),
        ]);
        assert_eq!(c, ctx("gitlab", "aaa", "main", None));
        let c = run(&[
            ("GITLAB_CI", "true"),
            ("CI_COMMIT_SHA", "merge"),
            ("CI_COMMIT_REF_NAME", "refs/merge-requests/5/merge"),
            ("CI_MERGE_REQUEST_SOURCE_BRANCH_SHA", "head"),
            ("CI_MERGE_REQUEST_SOURCE_BRANCH_NAME", "feature"),
            ("CI_MERGE_REQUEST_IID", "5"),
        ]);
        assert_eq!(c, ctx("gitlab", "head", "feature", Some(5)));
    }

    #[test]
    fn jenkins() {
        let c = run(&[
            ("JENKINS_URL", "https://ci.example.com/"),
            ("GIT_COMMIT", "aaa"),
            ("BRANCH_NAME", "PR-3"),
            ("CHANGE_BRANCH", "feature"),
            ("CHANGE_ID", "3"),
        ]);
        assert_eq!(c, ctx("jenkins", "aaa", "feature", Some(3)));
        let c = run(&[("JENKINS_HOME", "/var/jenkins"), ("GIT_COMMIT", "aaa"), ("GIT_BRANCH", "origin/main")]);
        assert_eq!(c, ctx("jenkins", "aaa", "main", None));
    }

    #[test]
    fn bitbucket() {
        let c = run(&[
            ("BITBUCKET_BUILD_NUMBER", "1"),
            ("BITBUCKET_COMMIT", "aaa"),
            ("BITBUCKET_BRANCH", "feature"),
            ("BITBUCKET_PR_ID", "8"),
        ]);
        assert_eq!(c, ctx("bitbucket", "aaa", "feature", Some(8)));
    }

    #[test]
    fn semaphore() {
        let c = run(&[
            ("SEMAPHORE", "true"),
            ("SEMAPHORE_GIT_SHA", "merge"),
            ("SEMAPHORE_GIT_BRANCH", "main"),
            ("SEMAPHORE_GIT_PR_SHA", "head"),
            ("SEMAPHORE_GIT_PR_BRANCH", "feature"),
            ("SEMAPHORE_GIT_PR_NUMBER", "6"),
        ]);
        assert_eq!(c, ctx("semaphore", "head", "feature", Some(6)));
    }

    #[test]
    fn travis() {
        let c = run(&[
            ("TRAVIS", "true"),
            ("TRAVIS_COMMIT", "aaa"),
            ("TRAVIS_BRANCH", "main"),
            ("TRAVIS_PULL_REQUEST", "false"),
            ("TRAVIS_PULL_REQUEST_SHA", ""),
            ("TRAVIS_PULL_REQUEST_BRANCH", ""),
        ]);
        assert_eq!(c, ctx("travis", "aaa", "main", None));
        let c = run(&[
            ("TRAVIS", "true"),
            ("TRAVIS_COMMIT", "merge"),
            ("TRAVIS_BRANCH", "main"),
            ("TRAVIS_PULL_REQUEST", "11"),
            ("TRAVIS_PULL_REQUEST_SHA", "head"),
            ("TRAVIS_PULL_REQUEST_BRANCH", "feature"),
        ]);
        assert_eq!(c, ctx("travis", "head", "feature", Some(11)));
    }
}
