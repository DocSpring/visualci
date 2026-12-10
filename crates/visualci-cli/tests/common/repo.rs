//! The repository `visualci review`'s and `visualci mcp --local`'s tests compare (included by those two only).

use std::path::{Path, PathBuf};

use crate::common::{git, init, png};

/// A repository whose visualci.yml maps `out/` to `refs/`: `home` changed (9 dirty pixels), `same` unchanged and
/// `new` added. Returns the temporary folder and the repository in it.
pub fn repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("my-app");
    init(&root, "local:\n  snapshots:\n    - new: out/{path}\n      reference: refs/{path}\n");
    png(&root.join("refs/home.png"), [255, 255, 255], 0);
    png(&root.join("refs/same.png"), [0, 0, 255], 0);
    png(&root.join("out/home.png"), [255, 255, 255], 9);
    png(&root.join("out/same.png"), [0, 0, 255], 0);
    png(&root.join("out/new.png"), [0, 255, 0], 0);
    (dir, root)
}

/// The paths staged in `root`'s git index, one per line.
pub fn staged(root: &Path) -> String {
    git(root, &["diff", "--cached", "--name-only"])
}
