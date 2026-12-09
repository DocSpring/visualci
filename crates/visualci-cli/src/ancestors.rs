//! A commit's ancestors, as the CLI sends them with a build (`parent_commits`).

/// A commit's ancestors, the nearest 100, nearest first, through every parent: a merge commit's history has both lines
/// (a pull request that merged its base branch in has the base branch's commits, sc-10572). Nearest by the number of
/// steps back, the first parent's first at each step, not by date as `git rev-list` sorts: the server takes the first
/// approved build in this list as the build's baseline, so after merging main in, the pull request's own approved
/// commit (one step back) stays ahead of main's newer one (one step back on the second line). `git` runs git and gives
/// its output.
pub fn parents_of(commit: &str, git: impl Fn(&[&str]) -> Option<String>) -> Vec<String> {
    walk(commit, commit, git)
}

/// The ancestors to send for a build of `commit`: [`parents_of`], unless what's checked out is a merge commit with
/// `commit` as a parent, as GitHub checks out a pull request (`refs/pull/<n>/merge`, its base branch's newest commit
/// merged with the pull request's head, which the CLI sends as the commit). The files were made from that merge, so
/// its other parents' history is the build's too: the pull request's own line first, then the base branch's, as if
/// the pull request had merged its base branch in (sc-10572). Without that, a pull request whose base branch had
/// moved on compared with the base branch's build at its merge-base, and the newer commits' snapshots it was showing
/// read as added (build #3981, 9 Dec 2026).
pub fn of_build(commit: &str, git: impl Fn(&[&str]) -> Option<String>) -> Vec<String> {
    let merge = git(&["rev-list", "--parents", "--max-count=1", "HEAD"]).filter(|line| {
        let mut ids = line.split_whitespace();
        ids.next().is_some_and(|head| head != commit) && ids.any(|parent| parent == commit)
    });
    match merge {
        Some(line) => walk(line.split_whitespace().next().unwrap_or(commit), commit, git),
        None => parents_of(commit, git),
    }
}

/// The nearest ancestors of `from` (itself left out), the walk starting at `first`'s parents, then `from`'s other
/// parents when `from` is a merge with `first` among them. `parents_of` is the walk with both the same commit.
fn walk(from: &str, first: &str, git: impl Fn(&[&str]) -> Option<String>) -> Vec<String> {
    const MOST: usize = 100;
    // The newest 400 commits of its history with their parents: enough for the nearest 100 on most histories.
    let Some(out) = git(&["rev-list", "--parents", "--max-count=400", from]) else { return Vec::new() };
    let graph: std::collections::HashMap<&str, Vec<&str>> = out
        .lines()
        .filter_map(|line| {
            let mut ids = line.split_whitespace();
            Some((ids.next()?, ids.collect()))
        })
        .collect();
    let head = out.split_whitespace().next().unwrap_or(from);
    let mut seen = std::collections::HashSet::from([head, first]);
    let others = graph.get(head).into_iter().flatten().copied().filter(|&p| p != first);
    let mut queue: std::collections::VecDeque<&str> = graph
        .get(first)
        .into_iter()
        .flatten()
        .copied()
        .chain(if head == first { None } else { Some(others) }.into_iter().flatten())
        .collect();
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
    /// sent too, one step back like the head's own parent, which comes first.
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
        assert_eq!(super::of_build(&f2, git), [f1, m3, m1, m2]);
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
