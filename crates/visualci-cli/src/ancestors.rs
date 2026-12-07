//! A commit's ancestors, as the CLI sends them with a build (`parent_commits`).

/// A commit's ancestors, the nearest 100, nearest first, through every parent: a merge commit's history has both lines
/// (a pull request that merged its base branch in has the base branch's commits, sc-10572). Nearest by the number of
/// steps back, the first parent's first at each step, not by date as `git rev-list` sorts: the server takes the first
/// approved build in this list as the build's baseline, so after merging main in, the pull request's own approved
/// commit (one step back) stays ahead of main's newer one (one step back on the second line). `git` runs git and gives
/// its output.
pub fn parents_of(commit: &str, git: impl Fn(&[&str]) -> Option<String>) -> Vec<String> {
    const MOST: usize = 100;
    // The newest 400 commits of its history with their parents: enough for the nearest 100 on most histories.
    let Some(out) = git(&["rev-list", "--parents", "--max-count=400", commit]) else { return Vec::new() };
    let graph: std::collections::HashMap<&str, Vec<&str>> = out
        .lines()
        .filter_map(|line| {
            let mut ids = line.split_whitespace();
            Some((ids.next()?, ids.collect()))
        })
        .collect();
    let head = out.split_whitespace().next().unwrap_or(commit);
    let mut seen = std::collections::HashSet::from([head]);
    let mut queue: std::collections::VecDeque<&str> = graph.get(head).into_iter().flatten().copied().collect();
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
