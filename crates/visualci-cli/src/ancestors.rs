//! A commit's ancestors, as the CLI sends them with a build (`parent_commits`).

/// A commit's ancestors, the nearest 100, nearest first, through every parent: a merge commit's history has both lines
/// (a pull request that merged its base branch in has the base branch's commits, sc-10572). Nearest by the number of
/// steps back, the first parent's first at each step, not by date as `git rev-list` sorts: the server takes the first
/// approved build in this list as the build's baseline, so after merging main in, the pull request's own approved
/// commit (one step back) stays ahead of main's newer one (one step back on the second line). `git` runs git and gives
/// its output.
pub fn parents_of(commit: &str, git: impl Fn(&[&str]) -> Option<String>) -> Vec<String> {
    let Some(out) = history(commit, &git) else { return Vec::new() };
    let graph = graph_of(&out);
    // rev-list's first line is the commit itself, by its full id whatever it was named by
    let head = out.split_whitespace().next().unwrap_or(commit);
    let mut seen = std::collections::HashSet::from([head]);
    walk(&graph, graph.get(head).cloned().unwrap_or_default(), &mut seen)
}

/// The ancestors to send for a build of `commit`: [`parents_of`], then, when what's checked out is a merge commit with
/// `commit` as a parent, its other parents' commits that aren't already in it, nearest first. GitHub checks out a pull
/// request as `refs/pull/<n>/merge`, its base branch's newest commit merged with the pull request's head (the commit the
/// CLI sends), and the files are made from that merge: without the base branch's newer commits, their approvals were
/// left out, and snapshots from them read as added (build #3981, 9 Dec 2026). They come after the head's whole history,
/// so the pull request's own approved build still anchors its baseline (the server takes the first approved build in
/// the list), and the base branch's newer approvals count through their commits.
pub fn of_build(commit: &str, git: impl Fn(&[&str]) -> Option<String>) -> Vec<String> {
    let merge = git(&["rev-list", "--parents", "--max-count=1", "HEAD"]).filter(|line| {
        let mut ids = line.split_whitespace();
        ids.next().is_some_and(|head| head != commit) && ids.any(|parent| parent == commit)
    });
    let Some(merge) = merge else { return parents_of(commit, git) };
    let mut ids = merge.split_whitespace();
    let merge_id = ids.next().unwrap_or_default();
    let others: Vec<&str> = ids.filter(|&p| p != commit).collect();
    // Each line's own history, so a pull request older than the base branch's newest 400 commits keeps its own
    let (own, base) = (history(commit, &git).unwrap_or_default(), history(merge_id, &git).unwrap_or_default());
    let mut graph = graph_of(&base);
    graph.extend(graph_of(&own));
    let mut seen = std::collections::HashSet::from([commit, merge_id]);
    let mut found = walk(&graph, graph.get(commit).cloned().unwrap_or_default(), &mut seen);
    found.extend(walk(&graph, others, &mut seen));
    found
}

/// Whether the checkout is a shallow clone (`actions/checkout`'s default depth, GitLab's `GIT_DEPTH`): its history stops
/// at the clone's edge, so a commit missing from what [`of_build`] finds may only be past it, and the server must not
/// read the history as complete.
pub fn shallow(git: impl Fn(&[&str]) -> Option<String>) -> bool {
    git(&["rev-parse", "--is-shallow-repository"]).as_deref() == Some("true")
}

/// The `git fetch` that completes a shallow checkout's history in GitHub Actions, so the workflow's `actions/checkout`
/// needs no `fetch-depth: 0`: the commit checked out (`head`, which on a pull request is GitHub's merge commit, the
/// pull request's head one of its parents), with its whole history. `None` outside GitHub Actions, in a complete
/// checkout, or without a commit to fetch. Other CI providers keep the checkout they were given.
pub fn history_fetch(in_github_actions: bool, shallow: bool, head: Option<&str>) -> Option<Vec<String>> {
    let head = head.filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    (in_github_actions && shallow).then(|| {
        ["fetch", "--no-tags", "--quiet", "--unshallow", "origin", head].iter().map(|a| (*a).to_string()).collect()
    })
}

/// Complete a shallow GitHub Actions checkout's history ([`history_fetch`]), then fetch `commit` too when it isn't
/// there (a checkout of another commit than the build's). Each fetch that fails is a warning: the build goes on with
/// the history there is, which VisualCI reads as possibly incomplete. `run` runs git and says whether it succeeded.
pub fn complete_history(
    in_github_actions: bool,
    commit: &str,
    git: impl Fn(&[&str]) -> Option<String>,
    run: impl Fn(&[&str]) -> bool,
) {
    let head = git(&["rev-parse", "HEAD"]);
    let Some(fetch) = history_fetch(in_github_actions, shallow(&git), head.as_deref()) else { return };
    let args: Vec<&str> = fetch.iter().map(String::as_str).collect();
    if !run(&args) {
        eprintln!(
            "visualci: warning: couldn't fetch the checkout's history (git fetch --unshallow failed), so VisualCI may \
             not find this commit's baseline. Give actions/checkout fetch-depth: 0 if this keeps happening."
        );
        return;
    }
    let commit_id = commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit());
    let object = format!("{commit}^{{commit}}");
    if commit_id && !run(&["cat-file", "-e", &object]) && !run(&["fetch", "--no-tags", "--quiet", "origin", commit]) {
        eprintln!("visualci: warning: couldn't fetch {commit}, so VisualCI may not find its baseline.");
    }
}

/// How long a history fetch may take before the build goes on without it.
pub const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Run `git` with `args` for [`complete_history`]: never asking for a password (`GIT_TERMINAL_PROMPT=0`, no stdin),
/// and stopped after `timeout`. Whether it finished and succeeded.
pub fn run_bounded(args: &[&str], timeout: std::time::Duration) -> bool {
    let child = std::process::Command::new("git")
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            _ => {
                eprintln!(
                    "visualci: warning: git {} took over {}s, so it was stopped",
                    args.join(" "),
                    timeout.as_secs()
                );
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// The newest 400 commits of a commit's history with their parents (`git rev-list --parents`): enough for the nearest
/// 100 on most histories.
fn history(commit: &str, git: &impl Fn(&[&str]) -> Option<String>) -> Option<String> {
    git(&["rev-list", "--parents", "--max-count=400", commit])
}

fn graph_of(out: &str) -> std::collections::HashMap<&str, Vec<&str>> {
    out.lines()
        .filter_map(|line| {
            let mut ids = line.split_whitespace();
            Some((ids.next()?, ids.collect()))
        })
        .collect()
}

/// Up to 100 commits reached from `start`, nearest first by steps back, the first parent's first at each step; none
/// already `seen`, and each one seen once it's found.
fn walk<'a>(
    graph: &std::collections::HashMap<&'a str, Vec<&'a str>>,
    start: Vec<&'a str>,
    seen: &mut std::collections::HashSet<&'a str>,
) -> Vec<String> {
    const MOST: usize = 100;
    let mut queue: std::collections::VecDeque<&str> = start.into();
    let mut found = Vec::new();
    while let Some(id) = queue.pop_front() {
        if found.len() == MOST {
            break;
        }
        if !seen.insert(id) {
            continue;
        }
        found.push(id.to_string());
        queue.extend(graph.get(id).into_iter().flatten().copied());
    }
    found
}

#[cfg(test)]
mod tests {
    /// A throwaway repository in the temp directory, with `git` run there and `commit` making an empty commit.
    struct Repo(std::path::PathBuf);

    impl Repo {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("visualci-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let repo = Self(dir);
            repo.git(&["init", "-q", "-b", "main"]).unwrap();
            repo
        }

        fn git(&self, args: &[&str]) -> Option<String> {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&self.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .ok()?;
            out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        }

        fn commit(&self, message: &str) -> String {
            self.git(&["commit", "-q", "--allow-empty", "-m", message]).unwrap();
            self.git(&["rev-parse", "HEAD"]).unwrap()
        }

        /// GitHub's checkout of a pull request: main's newest commit with the branch merged in, detached.
        fn merge_ref(&self, branch: &str) {
            self.git(&["checkout", "-q", "--detach", "main"]).unwrap();
            self.git(&["merge", "-q", "--no-ff", "--no-edit", branch]).unwrap();
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A fetch that hangs (here, git waiting on an alias that sleeps) is stopped at its timeout; one that finishes
    /// says whether it succeeded. Git runs with GIT_TERMINAL_PROMPT=0, so it never waits for a password.
    #[test]
    fn a_history_fetch_never_waits_past_its_timeout() {
        let started = std::time::Instant::now();
        let hung = super::run_bounded(&["-c", "alias.hang=!sleep 30", "hang"], std::time::Duration::from_millis(300));
        assert!(!hung);
        assert!(started.elapsed() < std::time::Duration::from_secs(10), "{:?}", started.elapsed());
        let prompt = "alias.prompt=!test \"$GIT_TERMINAL_PROMPT\" = 0";
        assert!(super::run_bounded(&["-c", prompt, "prompt"], std::time::Duration::from_secs(30)));
        assert!(!super::run_bounded(&["no-such-command"], std::time::Duration::from_secs(30)));
    }

    /// A clone with `--depth 1` says it's shallow; the repository it was cloned from doesn't.
    #[test]
    fn a_shallow_clone_says_so() {
        let full = Repo::new("shallow-source");
        full.commit("one");
        full.commit("two");
        assert!(!super::shallow(|a| full.git(a)));
        let clone = Repo(std::env::temp_dir().join(format!("visualci-shallow-clone-{}", std::process::id())));
        // A run that crashed with the same process id leaves its clone behind, and git won't clone into it.
        let _ = std::fs::remove_dir_all(&clone.0);
        let source = format!("file://{}", full.0.display());
        let cloned = std::process::Command::new("git")
            .args(["clone", "-q", "--depth", "1", &source])
            .arg(&clone.0)
            .status()
            .unwrap();
        assert!(cloned.success());
        assert!(super::shallow(|a| clone.git(a)));
    }

    /// Only a shallow GitHub Actions checkout with a commit checked out fetches its history.
    #[test]
    fn only_a_shallow_github_actions_checkout_fetches_its_history() {
        let head = "a".repeat(40);
        let fetch = super::history_fetch(true, true, Some(&head)).expect("a fetch");
        assert_eq!(fetch, ["fetch", "--no-tags", "--quiet", "--unshallow", "origin", head.as_str()]);
        assert_eq!(super::history_fetch(false, true, Some(&head)), None, "another CI keeps its checkout");
        assert_eq!(super::history_fetch(true, false, Some(&head)), None, "already complete");
        assert_eq!(super::history_fetch(true, true, None), None, "no checkout");
        assert_eq!(super::history_fetch(true, true, Some("HEAD")), None, "not a commit id");
    }

    /// actions/checkout's default: a depth-1 clone of GitHub's merge commit for a pull request. Completing the history
    /// gives the CLI the pull request head's ancestors and the base branch's, as fetch-depth: 0 did.
    #[test]
    fn a_shallow_merge_checkout_gets_its_whole_history() {
        let source = Repo::new("history-source");
        let m1 = source.commit("m1");
        source.git(&["checkout", "-q", "-b", "feature"]).unwrap();
        let f1 = source.commit("f1");
        let f2 = source.commit("f2");
        source.git(&["checkout", "-q", "main"]).unwrap();
        let m2 = source.commit("m2");
        source.merge_ref("feature");
        let merge = source.git(&["rev-parse", "HEAD"]).unwrap();
        source.git(&["update-ref", "refs/pull/7/merge", &merge]).unwrap();
        source.git(&["config", "uploadpack.allowAnySHA1InWant", "true"]).unwrap();
        let clone = Repo(std::env::temp_dir().join(format!("visualci-history-clone-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&clone.0);
        std::fs::create_dir_all(&clone.0).unwrap();
        clone.git(&["init", "-q"]).unwrap();
        clone.git(&["remote", "add", "origin", &format!("file://{}", source.0.display())]).unwrap();
        clone.git(&["fetch", "-q", "--depth=1", "origin", "+refs/pull/7/merge:refs/remotes/pull/7/merge"]).unwrap();
        clone.git(&["checkout", "-q", "--detach", &merge]).unwrap();
        let git = |args: &[&str]| clone.git(args);
        assert!(super::shallow(git));
        assert!(super::of_build(&f2, git).is_empty(), "a depth-1 clone has no history");
        let run = |args: &[&str]| clone.git(args).is_some();
        super::complete_history(true, &f2, git, run);
        assert!(!super::shallow(git));
        assert_eq!(super::of_build(&f2, git), [f1, m1, m2]);
    }

    /// A pull request's run on GitHub's merge commit, main unchanged since it branched: the head's history, and main's
    /// newest commit is the merge-base.
    #[test]
    fn a_merge_ref_checkout_sends_the_heads_history() {
        let repo = Repo::new("merge-ref");
        let m1 = repo.commit("m1");
        repo.git(&["checkout", "-q", "-b", "feature"]).unwrap();
        let f1 = repo.commit("f1");
        let f2 = repo.commit("f2");
        repo.merge_ref("feature");
        let git = |args: &[&str]| repo.git(args);
        assert_eq!(super::of_build(&f2, git), [f1, m1]);
    }

    /// Main moved on after the pull request branched: its newer commits are in the merge GitHub checked out, so they're
    /// sent too, after the head's whole history, so the pull request's own approved build stays its anchor.
    #[test]
    fn a_merge_ref_whose_main_is_ahead_sends_mains_newer_commits() {
        let repo = Repo::new("merge-ref-ahead");
        let m1 = repo.commit("m1");
        repo.git(&["checkout", "-q", "-b", "feature"]).unwrap();
        let f1 = repo.commit("f1");
        let f2 = repo.commit("f2");
        repo.git(&["checkout", "-q", "main"]).unwrap();
        let m2 = repo.commit("m2");
        let m3 = repo.commit("m3");
        let git = |args: &[&str]| repo.git(args);
        // Checked out at the head itself (a push, or a checkout of the head's commit): its own history only
        repo.git(&["checkout", "-q", "feature"]).unwrap();
        assert_eq!(super::of_build(&f2, git), [f1.clone(), m1.clone()]);
        repo.merge_ref("feature");
        assert_eq!(super::of_build(&f2, git), [f1, m1, m3, m2]);
    }

    /// A merge commit's history has both its parents' lines, nearest first: the base branch merged in is in it, and the
    /// branch's own commit comes before main's newer one.
    #[test]
    fn a_merge_commits_ancestors_include_both_lines() {
        let dir = std::env::temp_dir().join(format!("visualci-parents-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| -> Option<String> {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .ok()?;
            out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        };
        let commit = |message: &str| {
            git(&["commit", "-q", "--allow-empty", "-m", message]).unwrap();
            git(&["rev-parse", "HEAD"]).unwrap()
        };
        git(&["init", "-q", "-b", "main"]).unwrap();
        let m1 = commit("m1");
        git(&["checkout", "-q", "-b", "feature"]).unwrap();
        let f1 = commit("f1");
        git(&["checkout", "-q", "main"]).unwrap();
        let m2 = commit("m2");
        git(&["checkout", "-q", "feature"]).unwrap();
        git(&["merge", "-q", "--no-ff", "--no-edit", "main"]).unwrap();
        let merge = git(&["rev-parse", "HEAD"]).unwrap();
        let parents = super::parents_of(&merge, git);
        std::fs::remove_dir_all(&dir).unwrap();
        // Nearest first: both parents one step back, the branch's own first, then their parent.
        assert_eq!(parents, [f1, m2, m1]);
    }
}
