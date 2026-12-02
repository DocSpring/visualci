//! Bundles: many snapshot files in one tar archive compressed with zstd (`.tar.zst`). A build's images download as one
//! (`visualci build download`), and a client can upload many files as one (sc-8868). Both sides stream: entries are
//! written one at a time, and unpacking reads one at a time, so a bundle of thousands of images is never held whole.

use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

/// The zstd level: fast, and PNGs are already compressed, so a higher level saves little.
pub const LEVEL: i32 = 3;

/// The file at a bundle's top that describes its other files.
pub const MANIFEST: &str = "manifest.json";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("a bundle path must be relative, without `..` or empty parts: {0:?}")]
    UnsafePath(String),
    #[error("{path} is {size} bytes, more than the {max} a bundle entry may be")]
    EntryTooLarge { path: String, size: u64, max: u64 },
}

/// Writes a bundle to `W`, one entry at a time.
pub struct Writer<W: Write> {
    tar: tar::Builder<zstd::Encoder<'static, W>>,
}

impl<W: Write> Writer<W> {
    /// # Errors
    /// When the encoder can't start.
    pub fn new(out: W) -> Result<Self, Error> {
        let encoder = zstd::Encoder::new(out, LEVEL)?;
        let mut tar = tar::Builder::new(encoder);
        tar.mode(tar::HeaderMode::Deterministic);
        Ok(Self { tar })
    }

    /// Add a file at `path` (relative, `/`-separated) with these bytes.
    ///
    /// # Errors
    /// For an unsafe path, or when writing fails.
    pub fn add(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        safe_path(path)?;
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_entry_type(tar::EntryType::Regular);
        self.tar.append_data(&mut header, path, bytes)?;
        Ok(())
    }

    /// Finish the archive and the compressed stream, and return the output.
    ///
    /// # Errors
    /// When writing fails.
    pub fn finish(self) -> Result<W, Error> {
        let encoder = self.tar.into_inner()?;
        Ok(encoder.finish()?)
    }
}

/// Unpack a bundle into `dir`, creating it. Returns the paths written, relative to `dir`. Only regular files and
/// directories are written; a path that's absolute or climbs out with `..` stops the unpacking with an error.
///
/// # Errors
/// For a path that isn't safe, a stream that isn't a tar.zst, or when writing fails.
pub fn unpack(input: impl Read, dir: &Path) -> Result<Vec<PathBuf>, Error> {
    std::fs::create_dir_all(dir)?;
    let mut archive = tar::Archive::new(zstd::Decoder::new(input)?);
    let mut written = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let shown = path.to_string_lossy().into_owned();
        let relative = safe_path(&shown)?;
        match entry.header().entry_type() {
            tar::EntryType::Directory => std::fs::create_dir_all(dir.join(&relative))?,
            tar::EntryType::Regular => {
                let target = dir.join(&relative);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut file = std::fs::File::create(&target)?;
                io::copy(&mut entry, &mut file)?;
                written.push(relative);
            }
            // Links and anything else: skipped, so a bundle can't point outside `dir`
            _ => {}
        }
    }
    Ok(written)
}

/// Read a bundle's regular files one at a time, in archive order, without writing them anywhere: `f` gets each one's
/// safe relative path (`/`-separated) and bytes. Directories and links are skipped. An unsafe path, or an entry larger
/// than `max_entry_bytes` (refused before it's read), stops it with an error; so does an error from `f`, returned as
/// `Err(Ok(e))` while the bundle's own errors come as `Err(Err(_))`.
///
/// # Errors
/// As above.
pub fn for_each_entry<E>(
    input: impl Read,
    max_entry_bytes: u64,
    mut f: impl FnMut(&str, Vec<u8>) -> Result<(), E>,
) -> Result<(), Result<E, Error>> {
    let mut archive = tar::Archive::new(zstd::Decoder::new(input).map_err(|e| Err(e.into()))?);
    for entry in archive.entries().map_err(|e| Err(e.into()))? {
        let mut entry = entry.map_err(|e| Err(e.into()))?;
        if entry.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let shown = entry.path().map_err(|e| Err(e.into()))?.to_string_lossy().into_owned();
        let relative = safe_path(&shown).map_err(Err)?;
        let path = relative.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let size = entry.size();
        if size > max_entry_bytes {
            return Err(Err(Error::EntryTooLarge { path, size, max: max_entry_bytes }));
        }
        let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        (&mut entry).take(max_entry_bytes + 1).read_to_end(&mut bytes).map_err(|e| Err(e.into()))?;
        if bytes.len() as u64 > max_entry_bytes {
            return Err(Err(Error::EntryTooLarge { path, size: bytes.len() as u64, max: max_entry_bytes }));
        }
        f(&path, bytes).map_err(Ok)?;
    }
    Ok(())
}

/// The path as a relative path of normal parts, or an error.
fn safe_path(path: &str) -> Result<PathBuf, Error> {
    let p = Path::new(path);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return Err(Error::UnsafePath(path.to_string())),
        }
    }
    if out.as_os_str().is_empty() {
        return Err(Error::UnsafePath(path.to_string()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_unpacks_a_bundle() {
        let mut w = Writer::new(Vec::new()).unwrap();
        w.add("invoice/page-1/head.png", b"head").unwrap();
        w.add("invoice/page-1/base.png", b"base").unwrap();
        w.add(MANIFEST, b"{}").unwrap();
        let bytes = w.finish().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let written = unpack(bytes.as_slice(), dir.path()).unwrap();
        assert_eq!(written.len(), 3);
        assert_eq!(std::fs::read(dir.path().join("invoice/page-1/head.png")).unwrap(), b"head");
        assert_eq!(std::fs::read(dir.path().join(MANIFEST)).unwrap(), b"{}");
    }

    #[test]
    fn reads_entries_one_at_a_time_and_refuses_large_ones() {
        let mut w = Writer::new(Vec::new()).unwrap();
        w.add("a/one.png", b"one").unwrap();
        w.add("two.png", b"twotwo").unwrap();
        let bytes = w.finish().unwrap();
        let mut seen = Vec::new();
        for_each_entry::<()>(bytes.as_slice(), 100, |path, b| {
            seen.push((path.to_string(), b));
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, vec![("a/one.png".to_string(), b"one".to_vec()), ("two.png".to_string(), b"twotwo".to_vec())]);
        let err = for_each_entry::<()>(bytes.as_slice(), 4, |_, _| Ok(())).unwrap_err();
        assert!(matches!(err, Err(Error::EntryTooLarge { ref path, size: 6, max: 4 }) if path == "two.png"), "{err:?}");
        let stopped = for_each_entry(bytes.as_slice(), 100, |_, _| Err("stop")).unwrap_err();
        assert!(matches!(stopped, Ok("stop")));
    }

    #[test]
    fn refuses_paths_that_leave_the_directory() {
        let mut w = Writer::new(Vec::new()).unwrap();
        for bad in ["../x", "/etc/passwd", "a/../../x", ""] {
            assert!(matches!(w.add(bad, b"x"), Err(Error::UnsafePath(_))), "{bad}");
        }
        // A hand-made archive with an unsafe path is refused when unpacking
        let mut tar = tar::Builder::new(zstd::Encoder::new(Vec::new(), LEVEL).unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_entry_type(tar::EntryType::Regular);
        header.as_gnu_mut().unwrap().name[..5].copy_from_slice(b"../x\0");
        header.set_cksum();
        tar.append(&header, &b"x"[..]).unwrap();
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(unpack(bytes.as_slice(), dir.path()), Err(Error::UnsafePath(_))));
        assert!(!dir.path().parent().unwrap().join("x").exists());
    }
}
