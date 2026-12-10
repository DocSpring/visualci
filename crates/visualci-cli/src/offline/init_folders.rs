//! `visualci init`'s detectors for files no test tool claimed: a folder of new files that mirrors a folder of committed
//! references (`tmp/screenshots` and `spec/fixtures/screenshots`), and folders of new files with no references yet.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use visualci_core::local::Mapping;

use super::Proposal;
use super::scan::{Repo, common_dir, dir_of};

/// Where references go when the repository has none yet.
pub const REFERENCES: &str = "visualci/references";

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

fn overlaps(a: &str, b: &str) -> bool {
    a == b || inside(a, b) || inside(b, a)
}

/// Two folders, one of new files and one of committed references, where the same paths below each have the same
/// file name. For each new file and each reference with its name, every pair of folders that leaves them the same path
/// below counts once. The pairs that explain the most files win; among those, the shallowest pair of folders with the
/// same name (`tmp/screenshots` and `spec/fixtures/screenshots`), else the shallowest. A folder is used once.
pub fn mirrors(repo: &Repo) -> Vec<Proposal> {
    let mut by_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for path in repo.unclaimed(true) {
        by_name.entry(file_name(path)).or_default().push(path);
    }
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for new in repo.unclaimed(false) {
        let n: Vec<&str> = new.split('/').collect();
        let mut pairs = BTreeSet::new();
        for reference in by_name.get(file_name(new)).into_iter().flatten() {
            let r: Vec<&str> = reference.split('/').collect();
            let mut same = 1;
            while same < n.len() && same < r.len() && n[n.len() - 1 - same] == r[r.len() - 1 - same] {
                same += 1;
            }
            for below in 1..=same.min(n.len() - 1).min(r.len() - 1) {
                pairs.insert((n[..n.len() - below].join("/"), r[..r.len() - below].join("/")));
            }
        }
        for pair in pairs {
            *counts.entry(pair).or_default() += 1;
        }
    }
    let mut ranked: Vec<((String, String), usize)> = counts.into_iter().filter(|(_, n)| *n >= 2).collect();
    let named_alike = |(n, r): &(String, String)| n.rsplit('/').next() == r.rsplit('/').next();
    ranked.sort_by(|(a, x), (b, y)| {
        y.cmp(x).then(named_alike(b).cmp(&named_alike(a))).then(a.0.split('/').count().cmp(&b.0.split('/').count()))
    });
    let mut chosen: Vec<(String, String)> = Vec::new();
    for ((new, reference), _) in ranked {
        let clash =
            |(n, r): &(String, String)| [n, r].iter().any(|used| overlaps(used, &new) || overlaps(used, &reference));
        if overlaps(&new, &reference) || chosen.iter().any(clash) {
            continue;
        }
        chosen.push((new, reference));
    }
    chosen.into_iter().map(|(new, reference)| mirror(repo, &new, &reference)).collect()
}

/// The mapping for two mirrored folders, `complete` when every reference has its new file now (the tests write them
/// all on each run, so a reference without one was removed).
fn mirror(repo: &Repo, new: &str, reference: &str) -> Proposal {
    let (new_dir, reference_dir) = (format!("{new}/"), format!("{reference}/"));
    let written: BTreeSet<&str> = repo.unclaimed(false).filter_map(|p| p.strip_prefix(&new_dir)).collect();
    let complete =
        repo.unclaimed(true).filter_map(|p| p.strip_prefix(&reference_dir)).all(|rest| written.contains(rest));
    let mapping = Mapping {
        new: Some(format!("{new}/{{path}}")),
        reference: Some(format!("{reference}/{{path}}")),
        complete,
        ..Mapping::default()
    };
    Proposal::new(&new_dir, mapping).note(format!("References committed in {reference_dir}"))
}

/// Folders of new files with no references: one mapping per top folder (from the deepest folder its files share), to
/// references in [`REFERENCES`] that `visualci verify --update` writes. `complete`, since the tests write every file
/// on each run.
pub fn without_references(repo: &Repo) -> Vec<Proposal> {
    let mut groups: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for path in repo.unclaimed(false) {
        if let Some((top, _)) = path.split_once('/')
            && top != "visualci"
            && !repo.used.contains(top)
        {
            groups.entry(top).or_default().push(dir_of(path));
        }
    }
    let one = groups.len() == 1;
    groups
        .values()
        .map(|dirs| {
            // A folder named after a test file (`signup.cy.js`) holds one test's files: the folder is the one above.
            let mut root = common_dir(dirs.iter().map(String::as_str));
            while root.rsplit('/').next().is_some_and(|last| last.contains('.')) && root.contains('/') {
                root = dir_of(&root);
            }
            let references = if one { REFERENCES.to_string() } else { format!("{REFERENCES}/{root}") };
            let mapping = Mapping {
                new: Some(format!("{root}/{{path}}")),
                reference: Some(format!("{references}/{{path}}")),
                complete: true,
                ..Mapping::default()
            };
            Proposal::new(&format!("{root}/"), mapping).note(format!(
                "No references yet: `visualci verify --update` copies these files to {references}/ and stages them \
                 to commit"
            ))
        })
        .collect()
}
