//! Bundle uploads (sc-8868 part 3): a client with many new files for a build sends them as one tar.zst to one
//! presigned URL instead of one request each. Every file in it is named by its SHA-256, and a job checks each one
//! against its name before any is stored.
//!
//! A bundle is untrusted input from anyone with a project token, so:
//! - **Declared first.** The client lists every file (hash and size) and the bundle's compressed size. Only hashes this
//!   build's snapshots registered can be declared; at most [`MAX_FILES`], [`MAX_UNPACKED_BYTES`] in all, and a
//!   compressed size no larger than the files could take ([`max_compressed`]).
//! - **One URL, once.** The URL is signed for exactly the declared compressed size and lasts minutes; the bundle is
//!   unpacked once (pending, then uploaded, then unpacking, each a conditional update), and its object is deleted
//!   afterwards. A file may be in only one open bundle of a build, so bundles can't be declared over and over for the
//!   same files; declaring the same bundle again (a retry) returns it, and completing it again answers as the first
//!   time did.
//! - **Checked whole, then stored.** The job copies the object to a local file (stopping past the declared size) and
//!   reads it strictly (`visualci_core::bundle::for_each_file`): regular files only, safe names, the entry count, each
//!   file's size and the total capped at what was declared, so a zstd bomb stops at the limit. Every entry must be a
//!   declared hash not seen before, of its declared size, whose bytes hash to it, and every declared file must be
//!   there. Only when the whole bundle passes is anything stored: a bad bundle stores nothing, fails, and its build
//!   fails with the reason. A store that fails part-way isn't the bundle's fault: it goes back to uploaded for the
//!   sweep to try again, and fails only after [`MAX_ATTEMPTS`].

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use futures_util::StreamExt;

use laravel::db;
use laravel::model::create;
use serde::Deserialize;
use visualci_core::bundle::{self, Limits};

use crate::models::{Blob, Build, BundleUpload, Snapshot};
use crate::storage::BlobStore;
use crate::storage::blobs::{MAX_BLOB_BYTES, valid_sha256};

/// The most files one bundle may hold: one registration request's worth.
pub const MAX_FILES: usize = 1000;
/// The most one bundle may unpack to: the job copies the compressed bundle (about this size, as screenshots and PDFs
/// barely compress) to the worker's local disk, and holds up to [`PUT_BYTES_AT_ONCE`] of its files being stored plus
/// three more (one being read, one waiting, one next) in memory, so this and [`MAX_BLOB_BYTES`] are sized to a worker's disk and memory. The CLI sends
/// at most this much in one bundle.
pub const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;
/// How many times a bundle is unpacked when the store keeps failing part-way, before it fails.
pub const MAX_ATTEMPTS: i32 = 3;
/// How many of a bundle's files are sent to the store at once: one at a time, an unpack spent minutes waiting on the
/// store (6 Dec 2026).
const PUTS_AT_ONCE: usize = 8;
/// The most bytes of a bundle's files being sent at once. A file larger than this is still sent, alone.
const PUT_BYTES_AT_ONCE: u64 = MAX_BLOB_BYTES;
/// How many times one file is sent to the store before unpacking stops ([`MAX_ATTEMPTS`] then counts it).
const PUT_TRIES: u32 = 3;
/// An uploaded bundle no job has taken after this long is dispatched again (a lost dispatch, or a store that failed
/// part-way).
pub const REDISPATCH_AFTER_MINUTES: i32 = 10;
/// A bundle still unpacking this long after its last change has stopped (a worker killed by a deploy): it fails, and
/// its build with it, so the client sends the build again.
pub const STALE_AFTER_MINUTES: i32 = 20;
/// How long a bundle's object may stay in the bucket: one never completed, and any left by a client that PUT to its
/// URL again after it was unpacked, are deleted by the sweep.
pub const KEEP_MINUTES: i32 = 60;
/// How long unpacking one bundle may take.
const UNPACK_TIMEOUT: Duration = Duration::from_secs(14 * 60);

/// The error on a bundle whose unpacking stopped.
pub const STOPPED: &str = "unpacking the bundle stopped before it finished";

/// The most a bundle of `files` files that unpack to `unpacked` bytes may take compressed: zstd can make
/// incompressible data a little larger, and tar adds a 512-byte header and up to 511 bytes of padding a file, then
/// two empty blocks at the end.
#[must_use]
pub fn max_compressed(files: u64, unpacked: u64) -> u64 {
    unpacked.saturating_add(files.saturating_mul(1536)).saturating_add(64 * 1024)
}

/// One file a client declares it's sending.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Declared {
    pub sha256: String,
    pub size: u64,
}

/// Why a declaration or completion was refused: the request's own fault (400), or the bundle's state (409).
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Invalid(String),
    Conflict(String),
}

/// Record a bundle the client is about to upload, after checking what it declares against the limits and the build's
/// own snapshots. A declaration identical to an open one of the build's that's still pending (a retry) returns that
/// bundle; one naming a file another open bundle holds is refused. The caller checks the build is receiving.
///
/// # Errors
/// On a database error.
pub async fn declare(
    build: &Build,
    files: &[Declared],
    compressed: u64,
) -> laravel::Result<Result<BundleUpload, Refused>> {
    let invalid = |m: String| Ok(Err(Refused::Invalid(m)));
    if files.is_empty() {
        return invalid("a bundle declares at least one file".into());
    }
    if files.len() > MAX_FILES {
        return invalid(format!("a bundle holds at most {MAX_FILES} files; this one declares {}", files.len()));
    }
    let mut seen = HashSet::new();
    let mut unpacked: u64 = 0;
    for f in files {
        if !valid_sha256(&f.sha256) {
            return invalid(format!("{:?} isn't a SHA-256 (64 lowercase hex characters)", f.sha256));
        }
        if !seen.insert(f.sha256.as_str()) {
            return invalid(format!("{} is declared twice", f.sha256));
        }
        if f.size > MAX_BLOB_BYTES {
            return invalid(format!("{} is {} bytes, more than the {MAX_BLOB_BYTES} a file may be", f.sha256, f.size));
        }
        unpacked = unpacked.saturating_add(f.size);
    }
    if unpacked > MAX_UNPACKED_BYTES {
        return invalid(format!(
            "a bundle unpacks to at most {MAX_UNPACKED_BYTES} bytes; this one declares {unpacked}"
        ));
    }
    let most = max_compressed(files.len() as u64, unpacked);
    if compressed == 0 || compressed > most {
        return invalid(format!(
            "compressed_size {compressed} isn't possible for these files: it must be between 1 and {most} bytes"
        ));
    }
    // Only files this build's snapshots registered: a bundle can't store anything nobody asked for.
    let shas: Vec<String> = files.iter().map(|f| f.sha256.clone()).collect();
    let mut registered = HashSet::new();
    for chunk in shas.chunks(1000) {
        let rows = Snapshot::query()
            .filter(Snapshot::build_id.eq(build.id))
            .filter(Snapshot::source_blob.is_in(chunk.to_vec()))
            .get()
            .await?;
        registered.extend(rows.into_iter().filter_map(|s| s.source_blob));
    }
    if let Some(stray) = shas.iter().find(|s| !registered.contains(*s)) {
        return invalid(format!("{stray} isn't the file of any snapshot registered in this build"));
    }
    let build_id = build.id;
    let compressed = i64::try_from(compressed).unwrap_or(i64::MAX);
    let entries = serde_json::Value::Array(
        files.iter().map(|f| serde_json::json!({ "sha256": f.sha256, "size": f.size })).collect(),
    );
    db::transaction(async |_| {
        // One declaration at a time per build, so two can't both find a file free.
        db::query!("SELECT id FROM builds WHERE id = {build_id} FOR UPDATE").select().await?;
        let mut open = BundleUpload::query()
            .filter(BundleUpload::build_id.eq(build_id))
            .filter(BundleUpload::state.is_in(vec!["pending", "uploaded", "unpacking"]))
            .get()
            .await?;
        let wanted = file_set(files);
        if let Some(same) = open.iter().find(|b| {
            b.state == "pending" && b.compressed_bytes == compressed && file_set(&declared_files(&b.entries)) == wanted
        }) {
            // A retry: the bundle's hour starts again, unless the sweep expired it a moment ago.
            let same_id = same.id;
            let kept: Vec<i64> = db::query!(
                "UPDATE bundle_uploads SET updated_at = now() WHERE id = {same_id} AND state = 'pending' RETURNING id"
            )
            .select_as()
            .await?;
            if !kept.is_empty() {
                return Ok(Ok(same.clone()));
            }
            open.retain(|b| b.id != same_id);
        }
        for other in &open {
            let held: HashSet<String> = declared_files(&other.entries).into_iter().map(|d| d.sha256).collect();
            if let Some(f) = files.iter().find(|f| held.contains(&f.sha256)) {
                return Ok(Err(Refused::Conflict(format!(
                    "{} is in bundle {}, which is {}: a file is sent in one bundle at a time",
                    f.sha256, other.pid, other.state
                ))));
            }
        }
        let pid = laravel::str::uuid7();
        let bundle = create!(BundleUpload {
            pid: pid,
            build_id: build_id,
            object_key: format!("bundles/{pid}.tar.zst"),
            entries: entries.clone(),
            files: i32::try_from(files.len()).unwrap_or(i32::MAX),
            compressed_bytes: compressed,
            unpacked_bytes: i64::try_from(unpacked).unwrap_or(i64::MAX),
            state: "pending",
        })
        .await?;
        Ok(Ok(bundle))
    })
    .await
}

/// The files of a declaration, whatever order they came in.
fn file_set(files: &[Declared]) -> HashSet<(&str, u64)> {
    files.iter().map(|d| (d.sha256.as_str(), d.size)).collect()
}

/// What a bundle declared (empty if its record is unreadable, which a declaration written by [`declare`] never is).
fn declared_files(entries: &serde_json::Value) -> Vec<Declared> {
    serde_json::from_value(entries.clone()).unwrap_or_default()
}

/// The URL the client PUTs the bundle to: exactly its declared compressed size, for minutes.
#[must_use]
pub fn upload_url(store: &BlobStore, bundle: &BundleUpload) -> String {
    store.upload_url_for_key(&bundle.object_key, u64::try_from(bundle.compressed_bytes).unwrap_or(0))
}

/// The client has uploaded the bundle: check it's there with its declared size, mark it uploaded (once) and queue
/// the job that unpacks it. Returns the bundle's state. Completing it again (a client retrying a request whose answer
/// it lost) answers with its state and does nothing more; only an expired bundle is refused.
///
/// # Errors
/// On a database, storage or queue error.
pub async fn complete(bundle: &BundleUpload, store: &BlobStore) -> laravel::Result<Result<String, Refused>> {
    match bundle.state.as_str() {
        "pending" => {}
        "expired" => return Ok(Err(expired())),
        state => return Ok(Ok(state.to_string())),
    }
    let declared = u64::try_from(bundle.compressed_bytes).unwrap_or(0);
    match store.object_size(&bundle.object_key).await? {
        None => return Ok(Err(Refused::Invalid("nothing was uploaded to the bundle's URL".into()))),
        Some(size) if size != declared => {
            return Ok(Err(Refused::Invalid(format!(
                "the uploaded bundle is {size} bytes, not the {declared} declared"
            ))));
        }
        Some(_) => {}
    }
    let id = bundle.id;
    let taken = db::query!(
        "UPDATE bundle_uploads SET state = 'uploaded', updated_at = now() WHERE id = {id} AND state = 'pending'"
    )
    .update()
    .await?;
    if taken == 0 {
        // Completed meanwhile by a request racing this one, or expired by the sweep.
        let state = BundleUpload::find(id).await?.map_or_else(|| "expired".to_string(), |b| b.state);
        return Ok(if state == "expired" { Err(expired()) } else { Ok(state) });
    }
    crate::jobs::unpack_bundle::UnpackBundle { bundle_id: id }.dispatch().await?;
    Ok(Ok("uploaded".into()))
}

fn expired() -> Refused {
    Refused::Conflict(format!(
        "this bundle expired: it wasn't completed within {KEEP_MINUTES} minutes. Declare it again"
    ))
}

/// Why unpacking a bundle stopped: the bundle itself (it fails at once), or the store or the worker (it's tried
/// again, up to [`MAX_ATTEMPTS`]).
enum Failure {
    Refused(String),
    Transient(String),
}

/// Unpack an uploaded bundle: check it whole, then store its files. It ends `done`, or `failed` with the reason and
/// nothing stored; either way its object is deleted and its build, if it's processing, runs again. When the store
/// fails part-way, the files stored so far (all checked) are kept, and the bundle goes back to `uploaded` for the
/// sweep to dispatch again; after [`MAX_ATTEMPTS`] it fails.
///
/// # Errors
/// On a database or queue error (a bad bundle, or a store that keeps failing, is recorded on the bundle).
pub async fn unpack(bundle: BundleUpload, store: &BlobStore) -> laravel::Result<()> {
    let id = bundle.id;
    // One conditional update: a second job for the same bundle (a retry, the sweep's dispatch) finds it taken.
    let taken = db::query!(
        "UPDATE bundle_uploads SET state = 'unpacking', updated_at = now() WHERE id = {id} AND state = 'uploaded'"
    )
    .update()
    .await?;
    if taken == 0 {
        return Ok(());
    }
    let started = Instant::now();
    let mut stored = Vec::new();
    let mut took = Timings::default();
    let result = tokio::time::timeout(UNPACK_TIMEOUT, check_and_store(&bundle, store, &mut stored, &mut took))
        .await
        .unwrap_or_else(|_| {
            Err(Failure::Transient(format!("unpacking took longer than {} minutes", UNPACK_TIMEOUT.as_secs() / 60)))
        });
    // Whatever was stored passed the check, so it counts even when the store failed on a later file.
    let marking = Instant::now();
    mark_stored(&stored).await?;
    tracing::info!(
        bundle = %bundle.pid,
        build = bundle.build_id,
        files = took.files,
        stored = stored.len(),
        stored_bytes = stored.iter().map(|(_, size)| size).sum::<u64>(),
        download_ms = took.download.as_millis(),
        check_ms = took.check.as_millis(),
        store_ms = took.store.as_millis(),
        mark_ms = marking.elapsed().as_millis(),
        total_ms = started.elapsed().as_millis(),
        finished = result.is_ok(),
        "unpacked a bundle"
    );
    // Each ending only from `unpacking`: a sweep that took the bundle as stopped (a job past its time) decides instead.
    let ended = match result {
        Ok(()) => {
            db::query!(
                "UPDATE bundle_uploads SET state = 'done', error = NULL, updated_at = now() \
                 WHERE id = {id} AND state = 'unpacking'"
            )
            .update()
            .await?
        }
        Err(Failure::Transient(e)) if bundle.attempts + 1 < MAX_ATTEMPTS => {
            tracing::warn!(bundle = %bundle.pid, build = bundle.build_id, error = %e, "unpacking a bundle stopped; the sweep tries again");
            db::query!(
                "UPDATE bundle_uploads SET state = 'uploaded', attempts = attempts + 1, error = {e}, \
                   updated_at = now() WHERE id = {id} AND state = 'unpacking'"
            )
            .update()
            .await?;
            return Ok(());
        }
        Err(failure) => {
            let e = match failure {
                Failure::Refused(e) => e,
                Failure::Transient(e) => format!("the store kept failing ({MAX_ATTEMPTS} attempts): {e}"),
            };
            tracing::warn!(bundle = %bundle.pid, build = bundle.build_id, error = %e, "a bundle upload was refused");
            db::query!(
                "UPDATE bundle_uploads SET state = 'failed', attempts = attempts + 1, error = {e}, updated_at = now() \
                 WHERE id = {id} AND state = 'unpacking'"
            )
            .update()
            .await?
        }
    };
    if ended == 0 {
        return Ok(());
    }
    if let Err(e) = store.delete_object(&bundle.object_key).await {
        tracing::warn!(bundle = %bundle.pid, error = %e, "deleting an unpacked bundle failed; the sweep tries again");
    }
    wake(bundle.build_id).await
}

/// How long each part of one unpack took, logged when it ends: unpacks went from about a minute to over two on
/// 6 Dec 2026, with nothing saying which part grew.
#[derive(Default)]
struct Timings {
    files: usize,
    download: Duration,
    check: Duration,
    store: Duration,
}

/// Mark the files stored as uploaded, a thousand to a statement.
async fn mark_stored(stored: &[(String, u64)]) -> laravel::Result<()> {
    for chunk in stored.chunks(1000) {
        let rows = serde_json::Value::Array(
            chunk
                .iter()
                .map(|(sha256, size)| serde_json::json!({ "sha256": sha256, "size": i64::try_from(*size).unwrap_or(i64::MAX) }))
                .collect(),
        )
        .to_string();
        db::query!(
            "UPDATE blobs SET uploaded_at = now(), size = s.size, updated_at = now() \
             FROM jsonb_to_recordset({rows}::jsonb) AS s(sha256 text, size bigint) \
             WHERE blobs.sha256 = s.sha256 AND (blobs.uploaded_at IS NULL OR blobs.deleting)"
        )
        .update()
        .await?;
    }
    Ok(())
}

/// Run the build again if it's processing (it waits for its bundles); one still receiving runs when it's finalized.
async fn wake(build_id: i64) -> laravel::Result<()> {
    if Build::find(build_id).await?.is_some_and(|b| b.state == "processing") {
        crate::jobs::process_build::ProcessBuild { build_id }.dispatch().await?;
    }
    Ok(())
}

/// Copy the bundle to a local file, check every entry, and only then store the files the bucket doesn't have yet,
/// adding each stored file's hash and size to `stored` as it goes. The local copy can't change between the check and
/// the storing, as the object could (its URL still works for a few minutes).
async fn check_and_store(
    bundle: &BundleUpload,
    store: &BlobStore,
    stored: &mut Vec<(String, u64)>,
    took: &mut Timings,
) -> Result<(), Failure> {
    let declared: HashMap<String, u64> = serde_json::from_value::<Vec<Declared>>(bundle.entries.clone())
        .map_err(|e| Failure::Refused(format!("the bundle's declaration is unreadable: {e}")))?
        .into_iter()
        .map(|d| (d.sha256, d.size))
        .collect();
    let compressed = u64::try_from(bundle.compressed_bytes).unwrap_or(0);
    let unpacked = u64::try_from(bundle.unpacked_bytes).unwrap_or(0);
    let no_room = |e: std::io::Error| Failure::Transient(format!("no room to unpack: {e}"));
    took.files = declared.len();
    let phase = Instant::now();
    let temp = tempfile::NamedTempFile::new().map_err(no_room)?;
    let mut file = tokio::fs::File::from_std(temp.reopen().map_err(no_room)?);
    let copied = store
        .copy_object_to(&bundle.object_key, &mut file, compressed)
        .await
        .map_err(|e| Failure::Transient(format!("downloading the bundle failed: {e}")))?;
    match copied {
        None => return Err(Failure::Refused("the bundle is no longer in the bucket".into())),
        Some(n) if n != compressed => {
            return Err(Failure::Refused(format!("the bundle is {n} bytes, not the {compressed} declared")));
        }
        Some(_) => {}
    }
    drop(file);
    took.download = phase.elapsed();
    let phase = Instant::now();
    let limits = Limits { max_entries: declared.len(), max_entry_bytes: MAX_BLOB_BYTES, max_total_bytes: unpacked };

    // The check: every entry, without keeping any bytes.
    let path = temp.path().to_path_buf();
    let check = declared.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut seen = HashSet::new();
        let input = std::io::BufReader::new(std::fs::File::open(&path).map_err(|e| e.to_string())?);
        bundle::for_each_file(input, limits, |name, bytes| check_entry(&check, &mut seen, name, &bytes)).map_err(
            |e| match e {
                Ok(refused) => refused,
                Err(bad) => bad.to_string(),
            },
        )?;
        let missing = check.len() - seen.len();
        if missing > 0 {
            return Err(format!("the bundle is missing {missing} of the {} files it declared", check.len()));
        }
        Ok(())
    })
    .await
    .map_err(|e| Failure::Transient(format!("checking the bundle stopped: {e}")))?
    .map_err(Failure::Refused)?;
    took.check = phase.elapsed();
    let phase = Instant::now();

    // The storing: read it again, sending the files the bucket lacks to the store, several at once.
    let shas: Vec<String> = declared.keys().cloned().collect();
    let mut needed: HashMap<String, String> = HashMap::new();
    for chunk in shas.chunks(1000) {
        let blobs = Blob::query()
            .filter(Blob::sha256.is_in(chunk.to_vec()))
            .get()
            .await
            .map_err(|e| Failure::Transient(e.to_string()))?;
        for blob in blobs {
            if !super::blobs::is_uploaded(&blob) {
                needed.insert(blob.sha256, blob.content_type);
            }
        }
    }
    // One file waiting at a time, and at most PUT_BYTES_AT_ONCE being sent: files are up to MAX_BLOB_BYTES each, and a
    // worker has little memory. Files the bucket already has are skipped as they're read.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(String, Vec<u8>)>(1);
    let path = temp.path().to_path_buf();
    let wanted: HashSet<String> = needed.keys().cloned().collect();
    let reader = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let input = std::io::BufReader::new(std::fs::File::open(&path).map_err(|e| e.to_string())?);
        bundle::for_each_file(input, limits, |name, bytes| {
            if !wanted.contains(name) {
                return Ok(());
            }
            tx.blocking_send((name.to_string(), bytes)).map_err(|_| "storing stopped".to_string())
        })
        .map_err(|e| match e {
            Ok(stopped) => stopped,
            Err(bad) => bad.to_string(),
        })
    });
    let mut sending = futures_util::stream::FuturesUnordered::new();
    let (mut sending_bytes, mut next, mut read_all, mut failed) = (0u64, None::<(String, Vec<u8>)>, false, None);
    loop {
        // The next file starts when there's room for it, and always when nothing else is being sent.
        if let Some((sha256, bytes)) = next.take() {
            let size = bytes.len() as u64;
            if sending.is_empty() || (sending.len() < PUTS_AT_ONCE && sending_bytes + size <= PUT_BYTES_AT_ONCE) {
                sending_bytes += size;
                let content_type = needed.get(&sha256).map_or("application/octet-stream", String::as_str);
                sending.push(async move {
                    let sent = put(store, &sha256, bytes.into(), content_type).await;
                    (sha256, size, sent)
                });
            } else {
                next = Some((sha256, bytes));
            }
        }
        tokio::select! {
            Some((sha256, size, sent)) = sending.next(), if !sending.is_empty() => {
                sending_bytes -= size;
                match sent {
                    Ok(()) => stored.push((sha256, size)),
                    Err(e) => {
                        failed = Some(format!("storing {sha256} failed: {e}"));
                        break;
                    }
                }
            }
            file = rx.recv(), if next.is_none() && !read_all => match file {
                Some(file) => next = Some(file),
                None => read_all = true,
            },
            else => break,
        }
    }
    // Files still being sent when one failed are dropped unfinished: none counts as stored, and the next attempt sends
    // them again.
    drop(sending);
    drop(rx);
    let read = reader.await.map_err(|e| Failure::Transient(format!("reading the bundle stopped: {e}")))?;
    took.store = phase.elapsed();
    if let Some(e) = failed {
        return Err(Failure::Transient(e));
    }
    // The file was read whole once already, so a second read that fails is the worker's disk, not the bundle.
    read.map_err(Failure::Transient)
}

/// Send one file to the store, trying [`PUT_TRIES`] times with a pause between.
async fn put(store: &BlobStore, sha256: &str, bytes: bytes::Bytes, content_type: &str) -> laravel::Result<()> {
    let mut tries = 0;
    loop {
        tries += 1;
        match store.put_hashed(sha256, bytes.clone(), content_type).await {
            Ok(()) => return Ok(()),
            Err(e) if tries >= PUT_TRIES => return Err(e),
            Err(e) => {
                tracing::warn!(error = %e, tries, "storing a bundle's file failed; trying again");
                tokio::time::sleep(std::time::Duration::from_millis(500 * u64::from(tries))).await;
            }
        }
    }
}

/// Check one entry: a declared hash not seen before, of its declared size, whose bytes hash to it.
fn check_entry(
    declared: &HashMap<String, u64>,
    seen: &mut HashSet<String>,
    name: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let Some(&size) = declared.get(name) else {
        return Err(format!("the bundle holds {name:?}, which it didn't declare"));
    };
    if !seen.insert(name.to_string()) {
        return Err(format!("the bundle holds {name} twice"));
    }
    if bytes.len() as u64 != size {
        return Err(format!("{name} is {} bytes, not the {size} declared", bytes.len()));
    }
    let actual = visualci_core::sha256_hex(bytes);
    if actual != name {
        return Err(format!("{name} holds bytes whose SHA-256 is {actual}"));
    }
    Ok(())
}

/// Whether a build's bundles let it go on: none still arriving, and none refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// A bundle is uploaded or unpacking: the build waits, and runs again when it's done.
    Waiting,
    /// A bundle was refused: the build fails with this.
    Refused(String),
}

/// See [`Readiness`]. A bundle declared and never completed doesn't hold the build up: its files are missing, as any
/// file never uploaded is.
///
/// # Errors
/// On a database error.
pub async fn readiness(build_id: i64) -> laravel::Result<Readiness> {
    let rows = db::query!(
        "SELECT state, error, files FROM bundle_uploads \
         WHERE build_id = {build_id} AND state IN ('uploaded', 'unpacking', 'failed') ORDER BY id"
    )
    .select()
    .await?;
    let mut waiting = false;
    for row in &rows {
        let state: String = row.try_get("state")?;
        if state == "failed" {
            let error: Option<String> = row.try_get("error")?;
            let files: i32 = row.try_get("files")?;
            return Ok(Readiness::Refused(format!(
                "A bundle of {files} files was refused: {}. Send the build again; if it happens again, tell us with \
                 `support_send`.",
                error.unwrap_or_else(|| "no reason recorded".into())
            )));
        }
        waiting = true;
    }
    Ok(if waiting { Readiness::Waiting } else { Readiness::Ready })
}

/// What a sweep of bundles did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub redispatched: usize,
    pub stopped: usize,
    pub expired: usize,
}

/// The sweep: dispatch again uploaded bundles no job took ([`REDISPATCH_AFTER_MINUTES`]), try again ones whose
/// unpacking stopped ([`STALE_AFTER_MINUTES`]), failing them on the last of [`MAX_ATTEMPTS`] and running their builds
/// again (so they fail with it), and delete the objects of bundles older than [`KEEP_MINUTES`] that are finished or
/// were never completed.
///
/// # Errors
/// On a database or queue error. An object the store can't delete is logged and left for the next sweep.
pub async fn sweep(store: Option<&BlobStore>) -> laravel::Result<Swept> {
    let mut swept = Swept::default();
    let minutes = REDISPATCH_AFTER_MINUTES;
    // Marked as it's dispatched, so the next sweep leaves it to that job for another while.
    let lost: Vec<i64> = db::query!(
        "UPDATE bundle_uploads SET updated_at = now() \
         WHERE state = 'uploaded' AND updated_at < now() - make_interval(mins => {minutes}) RETURNING id"
    )
    .select_as()
    .await?;
    for bundle_id in lost {
        crate::jobs::unpack_bundle::UnpackBundle { bundle_id }.dispatch().await?;
        swept.redispatched += 1;
    }
    // A worker killed mid-unpack (a deploy) is an attempt like any other: back to uploaded, failing on the last.
    let (stale, max) = (STALE_AFTER_MINUTES, MAX_ATTEMPTS);
    let stopped = db::query!(
        "UPDATE bundle_uploads SET attempts = attempts + 1, error = {STOPPED}, updated_at = now(), \
           state = CASE WHEN attempts + 1 >= {max} THEN 'failed' ELSE 'uploaded' END \
         WHERE state = 'unpacking' AND updated_at < now() - make_interval(mins => {stale}) \
         RETURNING id, build_id, state"
    )
    .select()
    .await?;
    for row in &stopped {
        let (bundle_id, build_id, state): (i64, i64, String) =
            (row.try_get("id")?, row.try_get("build_id")?, row.try_get("state")?);
        if state == "failed" {
            swept.stopped += 1;
            wake(build_id).await?;
        } else {
            crate::jobs::unpack_bundle::UnpackBundle { bundle_id }.dispatch().await?;
            swept.redispatched += 1;
        }
    }
    if let Some(store) = store {
        let keep = KEEP_MINUTES;
        let old: Vec<BundleUpload> = db::query!(
            "SELECT * FROM bundle_uploads WHERE state IN ('pending', 'done', 'failed', 'expired') AND object_key <> '' \
             AND updated_at < now() - make_interval(mins => {keep}) ORDER BY id LIMIT 1000"
        )
        .select_as()
        .await?;
        for bundle in old {
            let id = bundle.id;
            // A pending bundle is expired before its object goes, in one conditional update: one completed (or
            // declared again) since the select keeps its object.
            if bundle.state == "pending" {
                let claimed = db::query!(
                    "UPDATE bundle_uploads SET state = 'expired', updated_at = now() WHERE id = {id} \
                     AND state = 'pending' AND updated_at < now() - make_interval(mins => {keep})"
                )
                .update()
                .await?;
                if claimed == 0 {
                    continue;
                }
            }
            match store.delete_object(&bundle.object_key).await {
                Ok(()) => {
                    db::query!("UPDATE bundle_uploads SET object_key = '' WHERE id = {id}").update().await?;
                    swept.expired += 1;
                }
                Err(e) => tracing::warn!(bundle = %bundle.pid, error = %e, "deleting a bundle's object failed"),
            }
        }
    }
    Ok(swept)
}
