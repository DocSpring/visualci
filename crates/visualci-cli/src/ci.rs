//! The commit, branch and pull request of the current CI run, read from the CI provider's environment variables.
//!
//! `VISUALCI_COMMIT`, `VISUALCI_BRANCH` and `VISUALCI_PR` always win. Otherwise the provider is detected from the
//! variable it always sets, and only that provider's variables are read, so a stray `GIT_COMMIT` on another system
//! can't leak in. On pull requests the head commit and the branch's own name are preferred to the merge commit and
//! the target branch some providers report. The target branch is reported apart, as `base_branch`: a pull request's
//! build compares with what its base branch approved (`VISUALCI_BASE_BRANCH` wins here too).

/// What the provider told us. Each field is `None` when it didn't say, and the caller falls back to git.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CiContext {
    pub provider: Option<&'static str>,
    pub commit: Option<String>,
    pub branch: Option<String>,
    pub pr_number: Option<i32>,
    /// The branch a pull request merges into, when the provider says.
    pub base_branch: Option<String>,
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
            // CircleCI doesn't name a pull request's base branch.
            base_branch: None,
        }
    } else if get("FORGEJO_ACTIONS").is_some() || get("GITEA_ACTIONS").is_some() {
        // Forgejo and Gitea Actions set every `GITHUB_*` variable too, so they're told apart first.
        forgejo(&get, read_file)
    } else if get("GITHUB_ACTIONS").is_some() {
        github(&get, read_file)
    } else if get("BUILDKITE").is_some() {
        CiContext {
            provider: Some("buildkite"),
            // Buildkite sets the commit to "HEAD" on builds started without one.
            commit: get("BUILDKITE_COMMIT").filter(|c| c != "HEAD"),
            branch: get("BUILDKITE_BRANCH"),
            pr_number: pr(&["BUILDKITE_PULL_REQUEST"]),
            base_branch: get("BUILDKITE_PULL_REQUEST_BASE_BRANCH"),
        }
    } else if get("CI").as_deref() == Some("woodpecker") {
        // Woodpecker sets CI_COMMIT_SHA and CI_COMMIT_BRANCH, as GitLab does, so it's told apart first. On pull
        // requests CI_COMMIT_BRANCH is the target branch.
        let pull = pr(&["CI_COMMIT_PULL_REQUEST"]);
        CiContext {
            provider: Some("woodpecker"),
            commit: get("CI_COMMIT_SHA"),
            branch: pull.and_then(|_| get("CI_COMMIT_SOURCE_BRANCH")).or_else(|| get("CI_COMMIT_BRANCH")),
            pr_number: pull,
            base_branch: get("CI_COMMIT_TARGET_BRANCH"),
        }
    } else if get("GITLAB_CI").is_some() {
        let branch = first(&["CI_MERGE_REQUEST_SOURCE_BRANCH_NAME", "CI_COMMIT_BRANCH", "CI_COMMIT_REF_NAME"]);
        // A fork's merge request: the branch is the fork's, named `<fork path>:<branch>` as VisualCI names it from
        // GitLab's merge event (like GitHub's `owner:branch`), so a fork's `main` is never the project's `main`.
        let fork = get("CI_MERGE_REQUEST_SOURCE_PROJECT_ID")
            .filter(|source| get("CI_MERGE_REQUEST_PROJECT_ID").as_ref() != Some(source))
            .and_then(|_| get("CI_MERGE_REQUEST_SOURCE_PROJECT_PATH"));
        CiContext {
            provider: Some("gitlab"),
            // Merged results pipelines run on a merge commit; the source branch's commit is set alongside it.
            commit: first(&["CI_MERGE_REQUEST_SOURCE_BRANCH_SHA", "CI_COMMIT_SHA"]),
            branch: match (fork, branch) {
                (Some(fork), Some(branch)) => Some(format!("{fork}:{branch}")),
                (_, branch) => branch,
            },
            pr_number: pr(&["CI_MERGE_REQUEST_IID"]),
            base_branch: get("CI_MERGE_REQUEST_TARGET_BRANCH_NAME"),
        }
    } else if get("JENKINS_URL").is_some() || get("JENKINS_HOME").is_some() {
        CiContext {
            provider: Some("jenkins"),
            commit: get("GIT_COMMIT"),
            // Multibranch pull request jobs are named PR-12; CHANGE_BRANCH is the branch itself.
            branch: first(&["CHANGE_BRANCH", "BRANCH_NAME"])
                .or_else(|| get("GIT_BRANCH").map(|b| b.strip_prefix("origin/").map(str::to_string).unwrap_or(b))),
            pr_number: pr(&["CHANGE_ID"]),
            base_branch: get("CHANGE_TARGET"),
        }
    } else if get("BITBUCKET_BUILD_NUMBER").is_some() {
        CiContext {
            provider: Some("bitbucket"),
            commit: get("BITBUCKET_COMMIT"),
            branch: get("BITBUCKET_BRANCH"),
            pr_number: pr(&["BITBUCKET_PR_ID"]),
            base_branch: get("BITBUCKET_PR_DESTINATION_BRANCH"),
        }
    } else if get("SEMAPHORE").is_some() {
        CiContext {
            provider: Some("semaphore"),
            // On pull requests SEMAPHORE_GIT_BRANCH is the target branch and SEMAPHORE_GIT_SHA its merge commit.
            commit: first(&["SEMAPHORE_GIT_PR_SHA", "SEMAPHORE_GIT_SHA"]),
            branch: first(&["SEMAPHORE_GIT_PR_BRANCH", "SEMAPHORE_GIT_BRANCH"]),
            pr_number: pr(&["SEMAPHORE_GIT_PR_NUMBER"]),
            base_branch: get("SEMAPHORE_GIT_PR_BRANCH").and_then(|_| get("SEMAPHORE_GIT_BRANCH")),
        }
    } else if get("TRAVIS").is_some() {
        CiContext {
            provider: Some("travis"),
            // On pull requests TRAVIS_BRANCH is the target branch and TRAVIS_COMMIT a merge commit.
            commit: first(&["TRAVIS_PULL_REQUEST_SHA", "TRAVIS_COMMIT"]),
            branch: first(&["TRAVIS_PULL_REQUEST_BRANCH", "TRAVIS_BRANCH"]),
            pr_number: pr(&["TRAVIS_PULL_REQUEST"]),
            base_branch: pr(&["TRAVIS_PULL_REQUEST"]).and_then(|_| get("TRAVIS_BRANCH")),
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
    if let Some(b) = get("VISUALCI_BASE_BRANCH") {
        ctx.base_branch = Some(b);
    }
    // No pull request, no base branch: a push build compares along its own history.
    if ctx.pr_number.is_none() {
        ctx.base_branch = None;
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
    // A fork's branch is named by its owner too (`octocat:main`, GitHub's head label), so a fork's `main` is never
    // taken for the project's default branch.
    let from_fork = pull.is_some_and(|p| {
        let head = p["head"]["repo"]["full_name"].as_str();
        head.is_some() && head != p["base"]["repo"]["full_name"].as_str()
    });
    let label = pull.and_then(|p| p["head"]["label"].as_str()).filter(|_| from_fork).map(str::to_string);
    // A merge queue's run (`merge_group`): the group's commit, on its queue branch (`gh-readonly-queue/main/pr-7-…`).
    // The server reads the queued pull request and the base branch from that name. No pull request number (and so no
    // base branch): the build is the queue's, and carries its pull requests' approvals.
    let group_sha = event.as_ref().and_then(|e| e["merge_group"]["head_sha"].as_str()).map(str::to_string);
    CiContext {
        provider: Some("github"),
        commit: head_sha.or(group_sha).or_else(|| get("GITHUB_SHA")),
        branch: label.or_else(|| get("GITHUB_HEAD_REF")).or_else(|| get("GITHUB_REF_NAME")),
        pr_number: number,
        base_branch: pull
            .and_then(|p| p["base"]["ref"].as_str())
            .map(str::to_string)
            .or_else(|| get("GITHUB_BASE_REF")),
    }
}

/// Forgejo or Gitea Actions: GitHub's variables and event payload, under another name. A fork's pull request names
/// its head branch without the owner (Forgejo's `label` is the branch alone), so the owner is added here, as GitHub's
/// label has it: a fork's `main` is never the project's `main`.
fn forgejo(get: &dyn Fn(&str) -> Option<String>, read_file: &dyn Fn(&str) -> Option<String>) -> CiContext {
    let mut ctx = github(get, read_file);
    ctx.provider = Some("forgejo");
    let event: Option<serde_json::Value> =
        get("GITHUB_EVENT_PATH").and_then(|p| read_file(&p)).and_then(|s| serde_json::from_str(&s).ok());
    let pull = event.as_ref().and_then(|e| e.get("pull_request"));
    let head = pull.and_then(|p| p["head"]["repo"]["full_name"].as_str());
    let fork_owner = pull
        .filter(|p| head.is_some() && head != p["base"]["repo"]["full_name"].as_str())
        .and_then(|_| head?.split_once('/').map(|(owner, _)| owner.to_string()));
    if let (Some(owner), Some(branch)) = (fork_owner, ctx.branch.as_deref())
        && !branch.contains(':')
    {
        let branch = pull.and_then(|p| p["head"]["ref"].as_str()).unwrap_or(branch).to_string();
        ctx.branch = Some(format!("{owner}:{branch}"));
    }
    ctx
}

/// Where this run is: `ci` when a CI provider (or `CI=true`) is detected, else `local-mac`, `local-linux` or
/// `local-<os>`, unless `VISUALCI_ENVIRONMENT` says otherwise. Screenshots keep a baseline set per environment.
pub fn environment(env: &dyn Fn(&str) -> Option<String>, provider: Option<&str>, os: &str) -> String {
    let get = |k: &str| env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(e) = get("VISUALCI_ENVIRONMENT") {
        return e;
    }
    if in_ci(env, provider) {
        return "ci".into();
    }
    match os {
        "macos" => "local-mac".into(),
        "linux" => "local-linux".into(),
        other => format!("local-{other}"),
    }
}

/// The tag this run builds, when the CI provider says it builds one (`v2.0.0` for a release workflow), for `visualci
/// release` without a version.
pub fn tag(env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let get = |k: &str| env(k).filter(|v| !v.is_empty());
    if get("GITHUB_REF_TYPE").as_deref() == Some("tag") {
        return get("GITHUB_REF_NAME");
    }
    [
        "CIRCLE_TAG",
        "CI_COMMIT_TAG",
        "BUILDKITE_TAG",
        "BITBUCKET_TAG",
        "SEMAPHORE_GIT_TAG_NAME",
        "TRAVIS_TAG",
        "TAG_NAME",
    ]
    .iter()
    .find_map(|k| get(k))
}

/// Whether this runs in CI: a detected provider, or `CI` set to anything but `false` or `0`.
pub fn in_ci(env: &dyn Fn(&str) -> Option<String>, provider: Option<&str>) -> bool {
    // Variables CI systems set, beyond the providers `detect` reads.
    const MARKERS: &[&str] = &[
        "TF_BUILD",
        "CODEBUILD_BUILD_ID",
        "TEAMCITY_VERSION",
        "JENKINS_URL",
        "DRONE",
        "BITBUCKET_BUILD_NUMBER",
        "BUILDKITE",
        "GITLAB_CI",
        "CIRCLECI",
        "GITHUB_ACTIONS",
        "FORGEJO_ACTIONS",
        "GITEA_ACTIONS",
        "TRAVIS",
        "SEMAPHORE",
        "APPVEYOR",
        "WOODPECKER",
        "HARNESS_BUILD_ID",
        "BUDDY",
        "CF_BUILD_ID",
    ];
    let set = |k: &str| env(k).map(|v| v.trim().to_string()).is_some_and(|v| !v.is_empty() && v != "false" && v != "0");
    provider.is_some() || set("CI") || MARKERS.iter().any(|k| set(k))
}

/// The CI job's page, for the build's details.
pub fn job_url(env: &dyn Fn(&str) -> Option<String>, provider: Option<&str>) -> Option<String> {
    let get = |k: &str| env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    match provider? {
        "circleci" => get("CIRCLE_BUILD_URL"),
        "github" => Some(format!(
            "{}/{}/actions/runs/{}",
            get("GITHUB_SERVER_URL").unwrap_or_else(|| "https://github.com".into()),
            get("GITHUB_REPOSITORY")?,
            get("GITHUB_RUN_ID")?
        )),
        // A run's page is numbered within its repository (Forgejo's `/actions/runs/{index}`)
        "forgejo" => Some(format!(
            "{}/{}/actions/runs/{}",
            get("GITHUB_SERVER_URL")?.trim_end_matches('/'),
            get("GITHUB_REPOSITORY")?,
            get("GITHUB_RUN_NUMBER")?
        )),
        "woodpecker" => get("CI_PIPELINE_URL"),
        "buildkite" => get("BUILDKITE_BUILD_URL"),
        "gitlab" => get("CI_JOB_URL"),
        "jenkins" => get("BUILD_URL"),
        "semaphore" => {
            get("SEMAPHORE_ORGANIZATION_URL").zip(get("SEMAPHORE_JOB_ID")).map(|(org, job)| format!("{org}/jobs/{job}"))
        }
        "travis" => get("TRAVIS_JOB_WEB_URL"),
        _ => None,
    }
}

/// The repository the CI job runs for, as its CI names it (a web or clone URL): the server links an unlinked project
/// to it, or warns when a linked project's build comes from another repository. Credentials in a clone URL are
/// dropped.
pub fn repository_url(env: &dyn Fn(&str) -> Option<String>, provider: Option<&str>) -> Option<String> {
    let get = |k: &str| env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let url = match provider? {
        "github" => Some(format!(
            "{}/{}",
            get("GITHUB_SERVER_URL").unwrap_or_else(|| "https://github.com".into()),
            get("GITHUB_REPOSITORY")?
        )),
        "forgejo" => Some(format!("{}/{}", get("GITHUB_SERVER_URL")?.trim_end_matches('/'), get("GITHUB_REPOSITORY")?)),
        "woodpecker" => get("CI_REPO_URL"),
        "gitlab" => get("CI_PROJECT_URL"),
        "bitbucket" => get("BITBUCKET_GIT_HTTP_ORIGIN"),
        "circleci" => get("CIRCLE_REPOSITORY_URL"),
        "buildkite" => get("BUILDKITE_REPO"),
        "jenkins" => get("GIT_URL"),
        "semaphore" => get("SEMAPHORE_GIT_URL"),
        "travis" => get("TRAVIS_REPO_SLUG").map(|slug| format!("https://github.com/{slug}")),
        _ => None,
    }?;
    Some(without_credentials(&url))
}

/// `https://user:token@host/path` → `https://host/path`.
fn without_credentials(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host_part, path) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
            let host = host_part.rsplit_once('@').map_or(host_part, |(_, h)| h);
            if path.is_empty() { format!("{scheme}://{host}") } else { format!("{scheme}://{host}/{path}") }
        }
        None => url.to_string(),
    }
}

fn parse_pr(v: &str) -> Option<i32> {
    v.trim().parse::<i32>().ok().filter(|n| *n > 0)
}

#[cfg(test)]
#[path = "ci_tests.rs"]
mod tests;
