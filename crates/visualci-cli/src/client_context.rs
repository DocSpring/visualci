//! Where a run comes from: CI or not, and its git context.

use super::*;

/// Whether this runs in CI (a detected provider, or `CI=true`).
pub fn running_in_ci() -> bool {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let provider = crate::ci::detect(&env, &|_| None).provider;
    crate::ci::in_ci(&env, provider)
}

/// Commit, branch, pull request number and ancestor commits, from CI variables or git.
/// The commit, branch, pull request and environment of this run, from the CI provider or git. `environment` overrides
/// the detected one (`publish --environment`); a run outside CI still records its user and machine.
pub fn git_context(environment: Option<&str>) -> serde_json::Value {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    };
    let ci = crate::ci::detect(&env, &|path| std::fs::read_to_string(path).ok());
    let commit = ci.commit.or_else(|| git(&["rev-parse", "HEAD"])).unwrap_or_else(|| "unknown".to_string());
    let branch =
        ci.branch.or_else(|| git(&["rev-parse", "--abbrev-ref", "HEAD"])).unwrap_or_else(|| "unknown".to_string());
    let pr_number = ci.pr_number;
    let base_branch = ci.base_branch;
    let in_ci = crate::ci::in_ci(&env, ci.provider);
    let environment =
        environment.map_or_else(|| crate::ci::environment(&env, ci.provider, std::env::consts::OS), str::to_string);
    let environment_info = if in_ci {
        json!({
            "provider": ci.provider,
            "job_url": crate::ci::job_url(&env, ci.provider),
            "repository_url": crate::ci::repository_url(&env, ci.provider),
            // GitHub-hosted runners' OS image (`ubuntu24`): the server warns when it changed since the baseline
            "image_os": env("ImageOS"),
        })
    } else {
        let machine = env("HOSTNAME")
            .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|h| h.trim().to_string()))
            .or_else(|| {
                Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            })
            .filter(|h| !h.is_empty());
        let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some();
        json!({ "user": env("USER").or_else(|| env("USERNAME")), "machine": machine, "dirty": dirty })
    };
    // actions/checkout fetches one commit by default: the history is fetched here, so workflows need no fetch-depth
    let run = |args: &[&str]| crate::ancestors::run_bounded(args, crate::ancestors::FETCH_TIMEOUT);
    crate::ancestors::complete_history(env("GITHUB_ACTIONS").as_deref() == Some("true"), &commit, git, run);
    let parents = crate::ancestors::of_build(&commit, git);
    let mut context = json!({
        "commit": commit, "branch": branch, "pr_number": pr_number, "base_branch": base_branch, "parent_commits": parents,
        "environment": environment, "environment_info": environment_info,
    });
    // A shallow clone's history stops at its edge: the server then can't tell a rebase from a build past it. In
    // `environment_info`, which servers store as it comes, so a server from before the field still takes the build.
    if crate::ancestors::shallow(git) {
        context["environment_info"]["shallow"] = json!(true);
    }
    context
}
