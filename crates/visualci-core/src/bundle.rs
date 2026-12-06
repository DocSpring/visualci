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
    #[error("{path} isn't a regular file (tar entry type {kind:?}): a bundle holds only files")]
    NotAFile { path: String, kind: char },
    #[error("the bundle has more than {max} entries")]
    TooManyEntries { max: usize },
    #[error("the bundle unpacks to more than {max} bytes")]
    TooLarge { max: u64 },
}

/// Limits on an untrusted bundle (a client's upload), checked as it's read, before an entry's bytes are: its entries
/// counted, each one's size, and their total, so a small archive that unpacks to far more (a zstd bomb) stops at the
/// limit rather than filling memory or disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_entries: usize,
    pub max_entry_bytes: u64,
    pub max_total_bytes: u64,
}

/// The largest zstd window a bundle may use (2^27 bytes, 128 MiB, zstd's own default limit), so a frame can't make
/// the decoder allocate more.
const WINDOW_LOG_MAX: u32 = 27;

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

/// Read an untrusted bundle's files one at a time, as [`for_each_entry`] does, but strictly: every entry must be a
/// regular file with a safe relative path. A directory, a link, a device, and the tar extensions that carry long names
/// or extra headers (GNU `L`/`K`, pax `x`/`g`, whose payloads tar would otherwise read whole into memory first) stop it
/// with [`Error::NotAFile`]. So do the [`Limits`]: more than `max_entries` entries, one larger than `max_entry_bytes`,
/// or more than `max_total_bytes` in all, each refused from the entry's header before its bytes are read. An error from
/// `f` comes back as `Err(Ok(e))`, the bundle's own as `Err(Err(_))`.
///
/// # Errors
/// As above.
pub fn for_each_file<E>(
    input: impl Read,
    limits: Limits,
    mut f: impl FnMut(&str, Vec<u8>) -> Result<(), E>,
) -> Result<(), Result<E, Error>> {
    for_each_wanted_file(input, limits, |_, _| Ok(Some(())), |name, bytes, ()| f(name, bytes))
}

/// [`for_each_file`], asking `want` about each file (its path and size, from its header) before its bytes are read:
/// `Some(t)` reads it and passes `t` on to `f` with its bytes, `None` skips it unread. A caller can take room for the
/// bytes before they exist (a share of a memory budget), or skip the files it doesn't need. The limits count every
/// file, read or skipped.
///
/// # Errors
/// As [`for_each_file`]'s, an error from `want` coming back as `Err(Ok(e))` too.
pub fn for_each_wanted_file<T, E>(
    input: impl Read,
    limits: Limits,
    mut want: impl FnMut(&str, u64) -> Result<Option<T>, E>,
    mut f: impl FnMut(&str, Vec<u8>, T) -> Result<(), E>,
) -> Result<(), Result<E, Error>> {
    let mut decoder = zstd::Decoder::new(input).map_err(|e| Err(e.into()))?;
    decoder.window_log_max(WINDOW_LOG_MAX).map_err(|e| Err(e.into()))?;
    let mut archive = tar::Archive::new(decoder);
    let entries = archive.entries().map_err(|e| Err(e.into()))?.raw(true);
    let (mut count, mut total) = (0usize, 0u64);
    for entry in entries {
        let mut entry = entry.map_err(|e| Err(e.into()))?;
        count += 1;
        if count > limits.max_entries {
            return Err(Err(Error::TooManyEntries { max: limits.max_entries }));
        }
        let shown = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let kind = entry.header().entry_type();
        if kind != tar::EntryType::Regular {
            return Err(Err(Error::NotAFile { path: shown, kind: char::from(kind.as_byte()) }));
        }
        let relative = safe_path(&shown).map_err(Err)?;
        let path = relative.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let size = entry.size();
        if size > limits.max_entry_bytes {
            return Err(Err(Error::EntryTooLarge { path, size, max: limits.max_entry_bytes }));
        }
        total = total.saturating_add(size);
        if total > limits.max_total_bytes {
            return Err(Err(Error::TooLarge { max: limits.max_total_bytes }));
        }
        let Some(wanted) = want(&path, size).map_err(Ok)? else { continue };
        let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        (&mut entry).take(size).read_to_end(&mut bytes).map_err(|e| Err(e.into()))?;
        if bytes.len() as u64 != size {
            return Err(Err(Error::Io(io::Error::new(io::ErrorKind::UnexpectedEof, format!("{path} ends early")))));
        }
        f(&path, bytes, wanted).map_err(Ok)?;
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

    const ROOMY: Limits = Limits { max_entries: 100, max_entry_bytes: 1 << 20, max_total_bytes: 1 << 24 };

    /// A tar.zst of one hand-made entry: any type and name, so the tests can build what `Writer` refuses to.
    fn raw_bundle(kind: tar::EntryType, name: &[u8], data: &[u8]) -> Vec<u8> {
        let mut tar = tar::Builder::new(zstd::Encoder::new(Vec::new(), LEVEL).unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_entry_type(kind);
        header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name);
        header.set_cksum();
        tar.append(&header, data).unwrap();
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn read_all(bytes: &[u8], limits: Limits) -> Result<Vec<(String, Vec<u8>)>, Error> {
        let mut seen = Vec::new();
        for_each_file::<()>(bytes, limits, |path, b| {
            seen.push((path.to_string(), b));
            Ok(())
        })
        .map_err(|e| e.expect_err("f never fails"))?;
        Ok(seen)
    }

    #[test]
    fn wanted_files_are_read_and_the_rest_skipped_unread_within_the_limits() {
        let mut w = Writer::new(Vec::new()).unwrap();
        w.add("one", b"one").unwrap();
        w.add("two", b"twotwo").unwrap();
        w.add("three", b"three").unwrap();
        let bytes = w.finish().unwrap();
        let (mut asked, mut read) = (Vec::new(), Vec::new());
        for_each_wanted_file::<usize, ()>(
            bytes.as_slice(),
            ROOMY,
            |path, size| {
                asked.push((path.to_string(), size));
                Ok((path != "two").then_some(asked.len()))
            },
            |path, b, n| {
                read.push((path.to_string(), b, n));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(asked, vec![("one".into(), 3), ("two".into(), 6), ("three".into(), 5)]);
        assert_eq!(read, vec![("one".into(), b"one".to_vec(), 1), ("three".into(), b"three".to_vec(), 3)]);
        // A skipped file still counts toward the total.
        let tight = Limits { max_total_bytes: 10, ..ROOMY };
        let err =
            for_each_wanted_file::<(), ()>(bytes.as_slice(), tight, |_, _| Ok(None), |_, _, ()| Ok(())).unwrap_err();
        assert!(matches!(err, Err(Error::TooLarge { max: 10 })), "{err:?}");
        let stopped = for_each_wanted_file::<(), _>(bytes.as_slice(), ROOMY, |_, _| Err("stop"), |_, _, ()| Ok(()));
        assert!(matches!(stopped, Err(Ok("stop"))));
    }

    #[test]
    fn strict_reading_gives_each_file() {
        let mut w = Writer::new(Vec::new()).unwrap();
        w.add("one", b"one").unwrap();
        w.add("two", b"twotwo").unwrap();
        let bytes = w.finish().unwrap();
        let seen = read_all(&bytes, ROOMY).unwrap();
        assert_eq!(seen, vec![("one".to_string(), b"one".to_vec()), ("two".to_string(), b"twotwo".to_vec())]);
    }

    #[test]
    fn strict_reading_refuses_anything_but_regular_files() {
        for (kind, letter) in [
            (tar::EntryType::Symlink, '2'),
            (tar::EntryType::Link, '1'),
            (tar::EntryType::Directory, '5'),
            (tar::EntryType::Char, '3'),
            (tar::EntryType::Block, '4'),
            (tar::EntryType::Fifo, '6'),
            (tar::EntryType::GNULongName, 'L'),
            (tar::EntryType::XHeader, 'x'),
            (tar::EntryType::XGlobalHeader, 'g'),
        ] {
            let bytes = raw_bundle(kind, b"x\0", b"");
            let err = read_all(&bytes, ROOMY).unwrap_err();
            assert!(matches!(err, Error::NotAFile { kind: k, .. } if k == letter), "{letter}: {err:?}");
        }
    }

    #[test]
    fn strict_reading_refuses_unsafe_paths() {
        for bad in [&b"../x\0"[..], b"/etc/passwd\0", b"a/../../x\0"] {
            let err = read_all(&raw_bundle(tar::EntryType::Regular, bad, b"x"), ROOMY).unwrap_err();
            assert!(matches!(err, Error::UnsafePath(_)), "{err:?}");
        }
    }

    #[test]
    fn strict_reading_stops_at_its_limits() {
        let mut w = Writer::new(Vec::new()).unwrap();
        for i in 0..5 {
            w.add(&format!("f{i}"), &[0u8; 1000]).unwrap();
        }
        let bytes = w.finish().unwrap();
        let few = Limits { max_entries: 4, ..ROOMY };
        assert!(matches!(read_all(&bytes, few), Err(Error::TooManyEntries { max: 4 })));
        let small = Limits { max_entry_bytes: 999, ..ROOMY };
        assert!(matches!(read_all(&bytes, small), Err(Error::EntryTooLarge { size: 1000, max: 999, .. })));
        let total = Limits { max_total_bytes: 4999, ..ROOMY };
        assert!(matches!(read_all(&bytes, total), Err(Error::TooLarge { max: 4999 })));
        assert_eq!(read_all(&bytes, Limits { max_total_bytes: 5000, ..ROOMY }).unwrap().len(), 5);
    }

    #[test]
    fn a_zstd_bomb_stops_at_the_total_without_unpacking_it() {
        // 256 MiB of zeros compresses to a few KiB; the header's size is refused before any of it is read.
        let mut tar = tar::Builder::new(zstd::Encoder::new(Vec::new(), LEVEL).unwrap());
        let mut header = tar::Header::new_gnu();
        header.set_size(1 << 28);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_path("bomb").unwrap();
        header.set_cksum();
        tar.append(&header, io::repeat(0).take(1 << 28)).unwrap();
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        assert!(bytes.len() < 1 << 20, "{} bytes compressed", bytes.len());
        let limits = Limits { max_entry_bytes: 1 << 29, ..ROOMY };
        assert!(matches!(read_all(&bytes, limits), Err(Error::TooLarge { .. })));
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
