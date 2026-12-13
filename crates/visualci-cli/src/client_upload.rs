//! Sending snapshots: each one's registration, the files the server lacks, uploaded once each or as one bundle.

use super::*;

const BATCH: usize = 500;
/// At most this many uploads to storage at once. Each PUT waits about a second however small the file (from a US
/// runner, 9 Dec 2026, sc-11751), so 100 new files took 14 s eight at once and 4.5 s 32 at once, with no write refused:
/// the 429s that once capped this came from identical files written together, now uploaded once (sc-9174).
const UPLOADS: usize = 32;
/// A batch needing more new files than this sends them as one bundle (sc-8868): one PUT instead of hundreds.
const BUNDLE_MIN_FILES: usize = 200;
/// A batch whose new files come to more than this uploads them one by one, as a bundle is built in memory.
const BUNDLE_MAX_BYTES: usize = 1024 * 1024 * 1024;

/// Every snapshot's registration and bytes (`registration`), hashed in parallel, in order.
///
/// # Errors
/// The first snapshot (in order) whose file can't be read or classified.
pub fn registrations(snapshots: &[Snapshot]) -> Result<Vec<(serde_json::Value, Vec<u8>)>> {
    timed(|| format!("hashed {} snapshots", snapshots.len()), || par_map(snapshots, registration))
}

/// The snapshots with every empty file (0 bytes) sent as a failed snapshot under its own name, saying so, so one empty
/// file doesn't refuse the whole upload (a tool that left a 0-byte PDF, sc-10698). Each is noted on stderr.
#[must_use]
pub fn empty_as_failed(snapshots: &[Snapshot]) -> Vec<Snapshot> {
    snapshots
        .iter()
        .map(|s| {
            let empty = s.error.is_none()
                && match &s.content {
                    Some(c) => c.is_empty(),
                    None => std::fs::metadata(&s.path).is_ok_and(|m| m.is_file() && m.len() == 0),
                };
            if !empty {
                return s.clone();
            }
            // Its kind from the file it is (names usually leave the extension out): a framework snapshot's is text
            let (error, kind) = if s.content.is_some() {
                (format!("the snapshot's content is empty (in {})", s.path.display()), "text".to_string())
            } else {
                let path = s.path.to_string_lossy();
                (format!("the file is empty (0 bytes): {path}"), failure_kind(&path, s.kind.as_deref()))
            };
            eprintln!("visualci: {}: {error}; sent as a failed snapshot", s.name);
            Snapshot { error: Some(error), kind: Some(kind), ..s.clone() }
        })
        .collect()
}

/// A failure's kind: the one given, else from the name's extension (`.png` an image, `.json` text), else a document.
#[must_use]
pub fn failure_kind(name: &str, given: Option<&str>) -> String {
    if let Some(kind) = given {
        return kind.to_string();
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" => "image",
        "txt" | "json" | "html" | "htm" | "md" | "xml" | "csv" | "yaml" | "yml" => "text",
        _ => "document",
    }
    .to_string()
}

impl Client {
    /// Register snapshots and upload the files the server doesn't have. Returns (registered, uploaded files).
    ///
    /// Each distinct file is uploaded once per run, however many snapshots hold it: the server answers an upload URL
    /// for every snapshot whose file it lacks, and identical files share one content-addressed key, which the store
    /// lets one client write only about once a second (sc-9174: 14 identical files written at once were refused with
    /// 429, and the upload failed).
    pub fn add_snapshots(&self, build_id: &str, snapshots: &[Snapshot]) -> Result<(usize, usize)> {
        let snapshots = &empty_as_failed(snapshots);
        // A run of `--runs` keeps them for comparing, and the last run's are sent after (sc-10697)
        if let Some(dir) = crate::stability::capture_dir() {
            crate::stability::capture(&dir, snapshots)?;
            return Ok((snapshots.len(), 0));
        }
        let mut uploaded = 0;
        let mut sent: HashSet<String> = HashSet::new();
        for chunk in snapshots.chunks(BATCH) {
            let (mut params, files): (Vec<_>, Vec<_>) = registrations(chunk)?.into_iter().unzip();
            crate::stability::mark_unstable(&mut params, chunk);
            let response =
                self.post(&format!("/api/v1/builds/{build_id}/snapshots"), &json!({ "snapshots": params }))?;
            let results = response["snapshots"].as_array().cloned().unwrap_or_default();
            let mut uploads: Vec<(String, String, Vec<u8>, String)> = Vec::new();
            for (((r, p), bytes), s) in results.iter().zip(&params).zip(files).zip(chunk) {
                let Some(url) = r["upload_url"].as_str() else { continue };
                if !sent.insert(p["sha256"].as_str().unwrap_or(url).to_string()) {
                    continue;
                }
                let content_type = r["content_type"].as_str().unwrap_or("application/octet-stream").to_string();
                let file = if s.content.is_some() {
                    format!("{} (from {})", s.name, s.path.display())
                } else {
                    s.path.display().to_string()
                };
                uploads.push((url.to_string(), content_type, bytes, file));
            }
            uploaded += uploads.len();
            let upload_bytes: usize = uploads.iter().map(|(_, _, b, _)| b.len()).sum();
            let count = uploads.len();
            if count > BUNDLE_MIN_FILES && upload_bytes <= BUNDLE_MAX_BYTES {
                let files: Vec<&[u8]> = uploads.iter().map(|(_, _, b, _)| b.as_slice()).collect();
                timed(|| format!("uploaded {count} files as one bundle"), || self.send_bundle(build_id, &files))
                    .with_context(|| format!("uploading {count} files as a bundle"))?;
                continue;
            }
            let next = std::sync::atomic::AtomicUsize::new(0);
            timed(
                || format!("uploaded {count} files, {} KB", upload_bytes / 1024),
                || {
                    std::thread::scope(|scope| -> Result<()> {
                        // Each thread takes the next file when it's done with one, so a large PDF holds up no others.
                        let (next, uploads) = (&next, &uploads);
                        let handles: Vec<_> = (0..UPLOADS.min(uploads.len()))
                            .map(|_| {
                                scope.spawn(move || -> Result<()> {
                                    let take = || next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                    while let Some((url, content_type, bytes, file)) = uploads.get(take()) {
                                        self.put_blob(url, content_type, bytes)
                                            .with_context(|| format!("uploading {file}"))?;
                                    }
                                    Ok(())
                                })
                            })
                            .collect();
                        for h in handles {
                            h.join().map_err(|_| anyhow::anyhow!("upload thread panicked"))??;
                        }
                        Ok(())
                    })
                },
            )?;
        }
        Ok((snapshots.len(), uploaded))
    }

    /// Send these files as one bundle (sc-8868): a tar.zst of each file named by its SHA-256, declared with each one's
    /// hash and size, PUT to the one URL the server signs for exactly its size, then completed. The server checks every
    /// file against its hash before storing any, and the build waits for it once finalized.
    fn send_bundle(&self, build_id: &str, files: &[&[u8]]) -> Result<()> {
        let mut writer = visualci_core::bundle::Writer::new(Vec::new())?;
        let mut declared = Vec::with_capacity(files.len());
        for bytes in files {
            let sha256 = visualci_core::sha256_hex(bytes);
            writer.add(&sha256, bytes)?;
            declared.push(json!({ "sha256": sha256, "size": bytes.len() }));
        }
        let bundle = writer.finish()?;
        let answer = self.post(
            &format!("/api/v1/builds/{build_id}/bundles"),
            &json!({ "files": declared, "compressed_size": bundle.len() }),
        )?;
        let (Some(id), Some(url)) = (answer["id"].as_str(), answer["upload_url"].as_str()) else {
            bail!("the server's answer to a bundle has no id or upload_url: {answer}");
        };
        self.put_blob(url, "application/zstd", &bundle).context("uploading the bundle")?;
        self.post(&format!("/api/v1/builds/{build_id}/bundles/{id}/complete"), &json!({}))?;
        Ok(())
    }

    /// Upload one file to its storage URL. The store limits how fast one client may write (R2 answers 429, 3 Dec
    /// 2026: a CI run's upload failed on one), and has bad moments: a 429, a 5xx or a dropped connection is tried
    /// again, up to six times in all, waiting longer each time or as long as `Retry-After` asks (at most 30 s), plus up
    /// to half as long again at random, so parallel uploads refused together don't all try again together.
    /// `--verbose` prints each retry.
    fn put_blob(&self, url: &str, content_type: &str, bytes: &[u8]) -> Result<()> {
        const TRIES: u32 = 6;
        let mut attempt = 1;
        loop {
            let sent = self.http.put(url).header("content-type", content_type).body(bytes.to_vec()).send();
            let wait = match sent {
                Ok(response) if response.status().is_success() => return Ok(()),
                Ok(response) if retryable(response.status()) && attempt < TRIES => {
                    jitter(retry_after(&response).unwrap_or_else(|| backoff(attempt)))
                }
                Ok(response) if retryable(response.status()) => {
                    bail!("the store refused it {TRIES} times, the last with {}", response.status())
                }
                Ok(response) => bail!("the store refused it with {}", response.status()),
                Err(e) if (e.is_timeout() || e.is_connect() || e.is_request()) && attempt < TRIES => {
                    jitter(backoff(attempt))
                }
                Err(e) => return Err(e.into()),
            };
            if verbose() {
                eprintln!(
                    "visualci: upload refused (try {attempt} of {TRIES}), trying again in {:.1} s",
                    wait.as_secs_f64()
                );
            }
            std::thread::sleep(wait);
            attempt += 1;
        }
    }
}

/// A snapshot's registration (as `POST /builds/:id/snapshots` takes it) and its bytes.
///
/// # Errors
/// When the file can't be read or classified.
pub fn registration(s: &Snapshot) -> Result<(serde_json::Value, Vec<u8>)> {
    if let Some(error) = &s.error {
        let kind = failure_kind(&s.name, s.kind.as_deref());
        return Ok((json!({ "name": s.name, "platform": s.platform, "kind": kind, "error": error }), Vec::new()));
    }
    let bytes = match &s.content {
        Some(c) => c.clone(),
        None => std::fs::read(&s.path).with_context(|| format!("reading {}", s.path.display()))?,
    };
    let (kind, fingerprint, mut content_type) = if s.content.is_some() {
        ("text", Some(visualci_core::sha256_hex(&bytes)), "text/plain")
    } else {
        classify(&s.path, &bytes)?
    };
    if kind == "text" {
        let name = s.path.file_name().and_then(|n| n.to_str());
        content_type =
            Format::detect(s.format.as_deref(), None, if s.content.is_some() { None } else { name }).content_type();
    }
    let mut params = json!({
        "name": s.name,
        "platform": s.platform,
        "kind": kind,
        "sha256": visualci_core::sha256_hex(&bytes),
        "size": bytes.len(),
        "content_type": content_type,
        "threshold": s.threshold,
        "engine": s.engine,
        "format": s.format,
        "ignore": s.ignore,
    });
    if let Some(meta) = &s.meta {
        params["meta"] = meta.clone();
    }
    // An image goes by its file's hash alone: the server fingerprints the files it doesn't have (sc-8999).
    if let Some(fingerprint) = fingerprint {
        params["fingerprint"] = json!(fingerprint);
    }
    Ok((params, bytes))
}

/// A registration as a manifest entry, normalized as the server stores the snapshot (`models::build_groups::entry_of`):
/// a text snapshot's format as the server detects it, the ignore rules as their full JSON.
///
/// # Errors
/// When the ignore rules aren't valid.
pub fn entry_of(params: &serde_json::Value) -> Result<visualci_core::manifest::Entry> {
    let str_of = |k: &str| params[k].as_str().map(str::to_string);
    let kind = str_of("kind").unwrap_or_default();
    let name = str_of("name").unwrap_or_default();
    let format = (kind == "text").then(|| {
        Format::detect(params["format"].as_str(), params["content_type"].as_str(), Some(&name)).as_str().to_string()
    });
    let ignore: visualci_core::snapshot_text::IgnoreRules = if params["ignore"].is_null() {
        visualci_core::snapshot_text::IgnoreRules::default()
    } else {
        serde_json::from_value(params["ignore"].clone()).context("reading a snapshot's ignore rules")?
    };
    Ok(visualci_core::manifest::Entry {
        name,
        platform: str_of("platform").unwrap_or_default(),
        kind,
        // An image's entry holds its file's hash, as `check_groups` tells the server (`image_hash`).
        fingerprint: str_of("fingerprint").or_else(|| str_of("sha256")).unwrap_or_default(),
        format,
        engine: str_of("engine"),
        threshold: params["threshold"].as_f64(),
        ignore_anti_aliasing: params["ignore_anti_aliasing"].as_bool(),
        ignore: serde_json::to_value(ignore)?,
    })
}

/// Kind, fingerprint and content type of a file. An image has no fingerprint here: it isn't decoded, and the server
/// fingerprints the images it hasn't seen (sc-8999). A PDF keeps its fingerprint, since its bytes change from run to
/// run (dates, IDs) while what it draws doesn't, and the fingerprint saves the upload and the render. An Office
/// document (DOCX, XLSX, PPTX, ODT, ODS, ODP) is a document too, converted to a PDF by the renderer, fingerprinted by
/// its parts without the ones every save changes ([`visualci_core::office::fingerprint`]).
pub fn classify(path: &Path, bytes: &[u8]) -> Result<(&'static str, Option<String>, &'static str)> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if bytes.starts_with(b"%PDF") {
        return Ok(("document", Some(visualci_core::pdf::fingerprint_bytes(bytes).document), "application/pdf"));
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if let Some(content_type) = visualci_core::office::content_type(name, bytes) {
        return Ok(("document", Some(visualci_core::office::fingerprint(bytes)), content_type));
    }
    let image_type = match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    };
    if let Some(content_type) = image_type {
        return Ok(("image", None, content_type));
    }
    let name = path.file_name().and_then(|n| n.to_str());
    Ok(("text", Some(visualci_core::sha256_hex(bytes)), Format::detect(None, None, name).content_type()))
}

#[cfg(test)]
#[path = "client_upload_tests.rs"]
mod tests;
