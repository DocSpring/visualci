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
    CiContext {
        provider: Some(provider),
        commit: Some(commit.into()),
        branch: Some(branch.into()),
        pr_number: pr,
        base_branch: None,
    }
}

fn into(base: &str, c: CiContext) -> CiContext {
    CiContext { base_branch: Some(base.into()), ..c }
}

#[test]
fn tags_come_from_the_ci_provider() {
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    };
    assert_eq!(tag(&env(&[("GITHUB_REF_TYPE", "tag"), ("GITHUB_REF_NAME", "v2.0.0")])).as_deref(), Some("v2.0.0"));
    assert_eq!(tag(&env(&[("GITHUB_REF_TYPE", "branch"), ("GITHUB_REF_NAME", "main")])), None);
    assert_eq!(tag(&env(&[("CIRCLE_TAG", "v1.2.3")])).as_deref(), Some("v1.2.3"));
    assert_eq!(tag(&env(&[("CI_COMMIT_TAG", "")])), None);
    assert_eq!(tag(&env(&[])), None);
}

#[test]
fn environments() {
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    };
    assert_eq!(environment(&env(&[]), Some("github"), "linux"), "ci");
    assert_eq!(environment(&env(&[("CI", "true")]), None, "linux"), "ci");
    assert_eq!(environment(&env(&[("CI", "false")]), None, "linux"), "local-linux");
    assert_eq!(environment(&env(&[]), None, "macos"), "local-mac");
    assert_eq!(environment(&env(&[]), None, "windows"), "local-windows");
    assert_eq!(environment(&env(&[("VISUALCI_ENVIRONMENT", "ci")]), None, "macos"), "ci");
    let gh = env(&[("GITHUB_REPOSITORY", "o/r"), ("GITHUB_RUN_ID", "9")]);
    assert_eq!(repository_url(&gh, Some("github")).as_deref(), Some("https://github.com/o/r"));
    let gl = env(&[("CI_PROJECT_URL", "https://gitlab.com/g/p")]);
    assert_eq!(repository_url(&gl, Some("gitlab")).as_deref(), Some("https://gitlab.com/g/p"));
    let jenkins = env(&[("GIT_URL", "https://x-token:secret@github.com/o/r.git")]);
    assert_eq!(repository_url(&jenkins, Some("jenkins")).as_deref(), Some("https://github.com/o/r.git"));
    assert_eq!(repository_url(&gh, None), None);
    assert_eq!(job_url(&gh, Some("github")).as_deref(), Some("https://github.com/o/r/actions/runs/9"));
    assert_eq!(job_url(&gh, None), None);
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
    // A base branch only goes with a pull request.
    assert_eq!(
        run(&[("VISUALCI_PR", "9"), ("VISUALCI_BASE_BRANCH", "release-1")]).base_branch.as_deref(),
        Some("release-1")
    );
    assert_eq!(run(&[("VISUALCI_PR", "false"), ("VISUALCI_BASE_BRANCH", "release-1")]).base_branch, None);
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
            ("GITHUB_BASE_REF", "main"),
            ("GITHUB_EVENT_PATH", "/event.json"),
        ],
        &[("/event.json", r#"{"pull_request":{"number":7,"head":{"sha":"head"},"base":{"ref":"release-1"}}}"#)],
    );
    assert_eq!(c, into("release-1", ctx("github", "head", "feature", Some(7))));
}

#[test]
fn github_merge_group_sends_the_queue_branch_and_its_commit_but_no_pull_request() {
    let branch = format!("gh-readonly-queue/release/v2/pr-7-{}", "b".repeat(40));
    let event = format!(
        r#"{{"merge_group":{{"head_sha":"group","head_ref":"refs/heads/{branch}","base_ref":"refs/heads/release/v2"}}}}"#
    );
    let c = run_with_files(
        &[
            ("GITHUB_ACTIONS", "true"),
            ("GITHUB_EVENT_NAME", "merge_group"),
            ("GITHUB_SHA", "group"),
            ("GITHUB_REF", &format!("refs/heads/{branch}")),
            ("GITHUB_REF_NAME", &branch),
            ("GITHUB_HEAD_REF", ""),
            ("GITHUB_EVENT_PATH", "/event.json"),
        ],
        &[("/event.json", &event)],
    );
    // The server reads pull request 7 and release/v2 from the branch's name.
    assert_eq!(c, ctx("github", "group", &branch, None));
}

#[test]
fn github_pull_request_from_a_fork_names_the_branch_by_its_owner() {
    let event = r#"{"pull_request":{"number":8,"head":{"sha":"head","label":"octocat:main","repo":{"full_name":"octocat/web"}},"base":{"repo":{"full_name":"acme/web"}}}}"#;
    let vars = [
        ("GITHUB_ACTIONS", "true"),
        ("GITHUB_SHA", "merge"),
        ("GITHUB_REF", "refs/pull/8/merge"),
        ("GITHUB_HEAD_REF", "main"),
        ("GITHUB_EVENT_PATH", "/event.json"),
    ];
    assert_eq!(run_with_files(&vars, &[("/event.json", event)]), ctx("github", "head", "octocat:main", Some(8)));
    // The same repository: the plain branch name.
    let same = event.replace("octocat/web", "acme/web");
    assert_eq!(run_with_files(&vars, &[("/event.json", &same)]), ctx("github", "head", "main", Some(8)));
}

#[test]
fn github_pull_request_without_the_payload() {
    let c = run(&[
        ("GITHUB_ACTIONS", "true"),
        ("GITHUB_SHA", "merge"),
        ("GITHUB_REF", "refs/pull/7/merge"),
        ("GITHUB_HEAD_REF", "feature"),
        ("GITHUB_BASE_REF", "release-1"),
    ]);
    assert_eq!(c, into("release-1", ctx("github", "merge", "feature", Some(7))));
}

#[test]
fn buildkite() {
    let c = run(&[
        ("BUILDKITE", "true"),
        ("BUILDKITE_COMMIT", "aaa"),
        ("BUILDKITE_BRANCH", "feature"),
        ("BUILDKITE_PULL_REQUEST", "12"),
        ("BUILDKITE_PULL_REQUEST_BASE_BRANCH", "main"),
    ]);
    assert_eq!(c, into("main", ctx("buildkite", "aaa", "feature", Some(12))));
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
        ("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", "release-1"),
    ]);
    assert_eq!(c, into("release-1", ctx("gitlab", "head", "feature", Some(5))));
    // From a fork: the fork's branch, named with the fork's path.
    let c = run(&[
        ("GITLAB_CI", "true"),
        ("CI_COMMIT_SHA", "head"),
        ("CI_MERGE_REQUEST_SOURCE_BRANCH_NAME", "main"),
        ("CI_MERGE_REQUEST_IID", "6"),
        ("CI_MERGE_REQUEST_PROJECT_ID", "1"),
        ("CI_MERGE_REQUEST_SOURCE_PROJECT_ID", "2"),
        ("CI_MERGE_REQUEST_SOURCE_PROJECT_PATH", "mallory/app"),
    ]);
    assert_eq!(c, ctx("gitlab", "head", "mallory/app:main", Some(6)));
}

#[test]
fn jenkins() {
    let c = run(&[
        ("JENKINS_URL", "https://ci.example.com/"),
        ("GIT_COMMIT", "aaa"),
        ("BRANCH_NAME", "PR-3"),
        ("CHANGE_BRANCH", "feature"),
        ("CHANGE_ID", "3"),
        ("CHANGE_TARGET", "main"),
    ]);
    assert_eq!(c, into("main", ctx("jenkins", "aaa", "feature", Some(3))));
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
        ("BITBUCKET_PR_DESTINATION_BRANCH", "main"),
    ]);
    assert_eq!(c, into("main", ctx("bitbucket", "aaa", "feature", Some(8))));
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
    assert_eq!(c, into("main", ctx("semaphore", "head", "feature", Some(6))));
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
    assert_eq!(c, into("main", ctx("travis", "head", "feature", Some(11))));
}

#[test]
fn forgejo_actions_is_told_apart_from_github() {
    let vars = [
        ("FORGEJO_ACTIONS", "true"),
        ("GITHUB_ACTIONS", "true"),
        ("GITHUB_SHA", "aaa"),
        ("GITHUB_REF", "refs/heads/main"),
        ("GITHUB_REF_NAME", "main"),
        ("GITHUB_SERVER_URL", "https://codeberg.org"),
        ("GITHUB_REPOSITORY", "o/r"),
        ("GITHUB_RUN_ID", "90210"),
        ("GITHUB_RUN_NUMBER", "12"),
    ];
    assert_eq!(run(&vars), ctx("forgejo", "aaa", "main", None));
    // Gitea Actions too
    assert_eq!(
        run(&[("GITEA_ACTIONS", "true"), ("GITHUB_SHA", "aaa"), ("GITHUB_REF_NAME", "main")]).provider,
        Some("forgejo")
    );
    let env = |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
    // The run's page is numbered within the repository, not by the server-wide run ID
    assert_eq!(job_url(&env, Some("forgejo")).as_deref(), Some("https://codeberg.org/o/r/actions/runs/12"));
    assert_eq!(repository_url(&env, Some("forgejo")).as_deref(), Some("https://codeberg.org/o/r"));
    assert!(in_ci(&|k| (k == "FORGEJO_ACTIONS").then(|| "true".to_string()), None));
}

#[test]
fn forgejo_pull_request_uses_the_head_commit() {
    let vars = [
        ("FORGEJO_ACTIONS", "true"),
        ("GITHUB_SHA", "merge"),
        ("GITHUB_REF", "refs/pull/3/head"),
        ("GITHUB_HEAD_REF", "feature"),
        ("GITHUB_BASE_REF", "main"),
        ("GITHUB_EVENT_PATH", "/event.json"),
    ];
    let event = r#"{"pull_request":{"number":3,"head":{"sha":"head","label":"feature","ref":"feature","repo":{"full_name":"acme/web"}},"base":{"ref":"main","repo":{"full_name":"acme/web"}}}}"#;
    assert_eq!(
        run_with_files(&vars, &[("/event.json", event)]),
        into("main", ctx("forgejo", "head", "feature", Some(3)))
    );
    // From a fork: Forgejo's label is the branch alone, so the fork's owner is added
    let fork = event
        .replacen("acme/web", "mallory/web", 1)
        .replace(r#""label":"feature","ref":"feature""#, r#""label":"main","ref":"main""#);
    let vars = [("GITHUB_HEAD_REF", "main"), vars[0], vars[1], vars[2], vars[4], vars[5]];
    assert_eq!(
        run_with_files(&vars, &[("/event.json", &fork)]),
        into("main", ctx("forgejo", "head", "mallory:main", Some(3)))
    );
}

#[test]
fn woodpecker() {
    let c = run(&[("CI", "woodpecker"), ("CI_COMMIT_SHA", "aaa"), ("CI_COMMIT_BRANCH", "main")]);
    assert_eq!(c, ctx("woodpecker", "aaa", "main", None));
    // A pull request: CI_COMMIT_BRANCH is the target branch
    let vars = [
        ("CI", "woodpecker"),
        ("CI_COMMIT_SHA", "head"),
        ("CI_COMMIT_BRANCH", "main"),
        ("CI_COMMIT_SOURCE_BRANCH", "feature"),
        ("CI_COMMIT_TARGET_BRANCH", "main"),
        ("CI_COMMIT_PULL_REQUEST", "4"),
        ("CI_PIPELINE_URL", "https://ci.codeberg.org/repos/7/pipeline/8"),
        ("CI_REPO_URL", "https://codeberg.org/o/r"),
    ];
    assert_eq!(run(&vars), into("main", ctx("woodpecker", "head", "feature", Some(4))));
    let env = |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string());
    assert_eq!(job_url(&env, Some("woodpecker")).as_deref(), Some("https://ci.codeberg.org/repos/7/pipeline/8"));
    assert_eq!(repository_url(&env, Some("woodpecker")).as_deref(), Some("https://codeberg.org/o/r"));
    // Not GitLab, though it sets GitLab's commit variables
    assert_eq!(run(&[("CI", "true"), ("CI_COMMIT_SHA", "aaa")]), CiContext::default());
}
