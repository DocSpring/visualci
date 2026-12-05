//! The folders app/ embeds at compile time (database/migrations through `laravel::db::migrations!`, the repository's
//! plugin/skills/ through `include_dir!`) aren't inputs Cargo or a compile cache (kache in CI) can see: a new file in one would
//! leave the crate's key unchanged and could ship a binary without it. So each folder's contents are hashed into an
//! environment variable the code that embeds it reads (`env!`), which makes them part of the key.
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::Hasher;
use std::path::Path;

fn hash_dir(hasher: &mut DefaultHasher, root: &Path, dir: &Path) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        hasher.write(path.strip_prefix(root).unwrap().to_string_lossy().as_bytes());
        if path.is_dir() {
            hash_dir(hasher, root, &path);
        } else {
            hasher.write(&fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())));
        }
    }
}

fn contents_hash(var: &str, dir: &str) {
    println!("cargo::rerun-if-changed={dir}");
    let mut hasher = DefaultHasher::new();
    hash_dir(&mut hasher, Path::new(dir), Path::new(dir));
    println!("cargo::rustc-env={var}={:016x}", hasher.finish());
}

fn main() {
    contents_hash("VISUALCI_MIGRATIONS_HASH", "database/migrations");
    contents_hash("VISUALCI_SKILLS_HASH", "../plugin/skills");
}
