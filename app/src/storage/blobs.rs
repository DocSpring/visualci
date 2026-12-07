//! Content-addressed blob storage on S3 (R2 in production, MinIO in development). Blobs live at `blobs/<sha256>`.
//! Clients and renderers upload and download through presigned URLs, so bytes never pass through the app; the server
//! itself reads blobs (images to diff) the same way.

use std::time::Duration;

use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};

use crate::config::Storage;

use super::errors::{error, refused, unavailable};

type Result<T> = laravel::Result<T>;

const URL_TTL: Duration = Duration::from_secs(3600);
/// An upload link lasts minutes, not an hour: the client uploads right after registering, and someone who got the link
/// for a hash before its real owner uploaded can't hold it long enough to overwrite the object later. Bytes are checked
/// against their hash whenever the server reads them, but a browser fetches blobs straight from the bucket.
const UPLOAD_TTL: Duration = Duration::from_secs(900);
/// The largest blob the server reads (and a client may declare): a PDF, screenshot or text file.
pub const MAX_BLOB_BYTES: u64 = 64 * 1024 * 1024;
/// Images embedded where VisualCI can't refresh the URL (a pull request comment, an agent's own comment): a week, the
/// longest a presigned URL can last.
const EMBED_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

/// What a read of a stored object found.
enum Checked {
    /// Nothing at the key.
    Missing,
    /// Bytes that hash to the expected SHA-256, and their size.
    Matches(u64),
    /// Bytes that don't hash to it, or more than [`MAX_BLOB_BYTES`].
    Wrong,
}

/// A write under way, its answer shared with every caller writing the same blob.
/// A write's answer, shared with callers waiting on the same blob: its message, and whether the store was out of
/// reach (so each caller's error says so).
type Writing = std::sync::Arc<tokio::sync::OnceCell<std::result::Result<(), (String, bool)>>>;

#[derive(Clone)]
pub struct BlobStore {
    bucket: Bucket,
    public_bucket: Bucket,
    credentials: Credentials,
    http: reqwest::Client,
    /// The blobs being written, by hash: shared by the store's clones ([`Self::put_hashed`]).
    writing: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, Writing>>>,
}

pub fn key(sha256: &str) -> Result<String> {
    if !valid_sha256(sha256) {
        return Err(error(format!("not a SHA-256 (64 lowercase hex characters): {sha256:?}")));
    }
    Ok(format!("blobs/{sha256}"))
}

/// Whether a string is a SHA-256 as blobs are named: exactly 64 lowercase hex characters. Anything else (`../x`, `a?b`)
/// would name another key, or change a presigned URL.
#[must_use]
pub fn valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl BlobStore {
    /// # Errors
    /// When an endpoint isn't a URL.
    pub fn new(settings: &Storage) -> Result<Self> {
        let bucket = |endpoint: &str| -> Result<Bucket> {
            let url = endpoint.parse().map_err(|e| error(format!("storage endpoint {endpoint}: {e}")))?;
            Bucket::new(url, UrlStyle::Path, settings.bucket.clone(), settings.region.clone())
                .map_err(|e| error(format!("storage bucket: {e}")))
        };
        Ok(Self {
            bucket: bucket(&settings.endpoint)?,
            public_bucket: bucket(settings.public_endpoint.as_deref().unwrap_or(&settings.endpoint))?,
            credentials: Credentials::new(settings.access_key_id.clone(), settings.secret_access_key.clone()),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .build()
                .map_err(|e| error(e.to_string()))?,
            writing: std::sync::Arc::default(),
        })
    }

    /// A URL a client can PUT the blob's bytes to. The client sends `Content-Type: content_type`.
    pub fn upload_url(&self, sha256: &str) -> Result<String> {
        Ok(self.public_bucket.put_object(Some(&self.credentials), &key(sha256)?).sign(UPLOAD_TTL).to_string())
    }

    /// A URL a browser or renderer can GET the blob from.
    pub fn download_url(&self, sha256: &str) -> Result<String> {
        Ok(self.public_bucket.get_object(Some(&self.credentials), &key(sha256)?).sign(URL_TTL).to_string())
    }

    /// A URL that keeps working for a week, for images embedded in a pull request comment or anywhere else VisualCI
    /// can't hand out a fresh one.
    pub fn embed_url(&self, sha256: &str) -> Result<String> {
        Ok(self.public_bucket.get_object(Some(&self.credentials), &key(sha256)?).sign(EMBED_TTL).to_string())
    }

    /// Whether the blob is in the bucket.
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn exists(&self, sha256: &str) -> Result<bool> {
        let url = self.bucket.head_object(Some(&self.credentials), &key(sha256)?).sign(URL_TTL);
        let response =
            super::retry::send(|| self.http.head(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
        Ok(response.status().is_success())
    }

    /// The blob's bytes, checked against its SHA-256: a client uploads under the hash it declares, so bytes that don't
    /// match (another account's file put under someone else's hash) are never used.
    ///
    /// # Errors
    /// When the blob is missing, doesn't match its hash, or the store can't be reached.
    pub async fn get(&self, sha256: &str) -> Result<Vec<u8>> {
        let url = self.bucket.get_object(Some(&self.credentials), &key(sha256)?).sign(URL_TTL);
        let response =
            super::retry::send(|| self.http.get(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
        if !response.status().is_success() {
            return Err(refused(response.status(), format!("blob {sha256}: HTTP {}", response.status())));
        }
        if response.content_length().is_some_and(|n| n > MAX_BLOB_BYTES) {
            return Err(error(format!("blob {sha256}: larger than {MAX_BLOB_BYTES} bytes")));
        }
        let mut response = response;
        // Sized from the store's Content-Length (checked above), not grown by doubling: a 64 MiB file held in 64 MiB,
        // not briefly 128 (sc-10076).
        let size = response.content_length().unwrap_or(0);
        let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        while let Some(chunk) = response.chunk().await.map_err(|e| unavailable(e.to_string()))? {
            if bytes.len() + chunk.len() > MAX_BLOB_BYTES as usize {
                return Err(error(format!("blob {sha256}: larger than {MAX_BLOB_BYTES} bytes")));
            }
            bytes.extend_from_slice(&chunk);
        }
        if visualci_core::sha256_hex(&bytes) != sha256 {
            return Err(error(format!("blob {sha256}: its bytes don't match its SHA-256")));
        }
        Ok(bytes)
    }

    /// The stored object's size when it's there, no larger than [`MAX_BLOB_BYTES`], and its bytes hash to `sha256`,
    /// read in chunks so a large PDF is never held whole; else `None`. An object that's there with the wrong bytes (or
    /// too many) is deleted, so the hash can be uploaded again. One the store can't find is left alone: blobs are shared
    /// by every project, and another build's upload may be landing, or the store may answer 404 for a moment, so a read
    /// that finds nothing never deletes anything (sc-9380). (Not the size a client declared: whoever registers a hash
    /// first declares it.)
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn verify(&self, sha256: &str) -> Result<Option<u64>> {
        match self.check_object(&key(sha256)?, sha256).await? {
            Checked::Matches(size) => Ok(Some(size)),
            Checked::Missing => Ok(None),
            Checked::Wrong => {
                self.delete(sha256).await?;
                Ok(None)
            }
        }
    }

    /// The size of the object at `key` when it's there, no larger than [`MAX_BLOB_BYTES`], and its bytes hash to
    /// `sha256`; else `None`. Nothing is deleted.
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn verify_object(&self, key: &str, sha256: &str) -> Result<Option<u64>> {
        Ok(match self.check_object(key, sha256).await? {
            Checked::Matches(size) => Some(size),
            Checked::Missing | Checked::Wrong => None,
        })
    }

    async fn check_object(&self, key: &str, sha256: &str) -> Result<Checked> {
        use sha2::Digest;
        let url = self.bucket.get_object(Some(&self.credentials), key).sign(URL_TTL);
        let mut response =
            super::retry::send(|| self.http.get(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
        if response.status().as_u16() == 404 {
            return Ok(Checked::Missing);
        }
        if !response.status().is_success() {
            return Err(refused(response.status(), format!("{key}: HTTP {}", response.status())));
        }
        let limit = MAX_BLOB_BYTES;
        let mut hasher = sha2::Sha256::new();
        let mut read: u64 = 0;
        let mut too_big = response.content_length().is_some_and(|n| n > limit);
        while !too_big && let Some(chunk) = response.chunk().await.map_err(|e| unavailable(e.to_string()))? {
            read += chunk.len() as u64;
            too_big = read > limit;
            hasher.update(&chunk);
        }
        Ok(if !too_big && hex::encode(hasher.finalize()) == sha256 { Checked::Matches(read) } else { Checked::Wrong })
    }

    /// A URL a client can PUT an object other than a blob to (a renderer's proof that it holds a PNG), for minutes. The
    /// size is part of the signature (`Content-Length`), so the URL takes exactly that many bytes and nothing larger.
    #[must_use]
    pub fn upload_url_for_key(&self, key: &str, size: u64) -> String {
        let length = size.to_string();
        let mut action = self.public_bucket.put_object(Some(&self.credentials), key);
        action.headers_mut().insert("content-length", length.as_str());
        action.sign(UPLOAD_TTL).to_string()
    }

    /// Store bytes under their SHA-256 and return it.
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn put(&self, bytes: impl Into<bytes::Bytes>, content_type: &str) -> Result<String> {
        let bytes: bytes::Bytes = bytes.into();
        let sha256 = visualci_core::sha256_hex(&bytes);
        self.put_hashed(&sha256, bytes, content_type).await?;
        Ok(sha256)
    }

    /// [`Self::put`] for bytes already checked to hash to `sha256` (a bundle's files, each checked as it's unpacked),
    /// without hashing them again.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn put_hashed(&self, sha256: &str, bytes: bytes::Bytes, content_type: &str) -> Result<()> {
        // Identical bytes share a key (the same diff overlay in many snapshots), and R2 limits writes to one key: a
        // blob already being written isn't written again at the same time, its caller waits for that write's answer.
        let cell = self.writing().entry(sha256.to_string()).or_default().clone();
        let answer = cell
            .get_or_init(|| async {
                // Out of the map when the write ends, or its caller drops it: a caller after that writes again.
                let _done = Done { store: self, sha256, cell: &cell };
                self.write(sha256, bytes, content_type)
                    .await
                    .map_err(|e| (e.to_string(), crate::domain::outage::store_unavailable(&e)))
            })
            .await
            .clone();
        answer.map_err(|(message, out_of_reach)| if out_of_reach { unavailable(message) } else { error(message) })
    }

    fn writing(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<String, Writing>> {
        self.writing.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Write a blob, tried again while the store is busy ([`super::retry`]).
    async fn write(&self, sha256: &str, bytes: bytes::Bytes, content_type: &str) -> Result<()> {
        let url = self.bucket.put_object(Some(&self.credentials), &key(sha256)?).sign(URL_TTL);
        let response =
            super::retry::send(|| self.http.put(url.clone()).header("content-type", content_type).body(bytes.clone()))
                .await
                .map_err(|e| unavailable(e.to_string()))?;
        let status = response.status();
        // Another process's write of the same blob can keep this one refused: fine when the blob is there and its bytes
        // hash to its name (bytes that don't, put under the hash through an upload URL, are deleted).
        if status.is_success() || ((status == 429 || status == 503) && matches!(self.verify(sha256).await, Ok(Some(_))))
        {
            return Ok(());
        }
        Err(refused(status, format!("storing blob {sha256}: HTTP {status}")))
    }

    /// Delete the blob from the store. Deleting one that isn't there succeeds.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn delete(&self, sha256: &str) -> Result<()> {
        let url = self.bucket.delete_object(Some(&self.credentials), &key(sha256)?).sign(URL_TTL);
        let response =
            super::retry::send(|| self.http.delete(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            Err(refused(status, format!("deleting blob {sha256}: HTTP {status}")))
        }
    }

    /// A URL a client can GET a stored object other than a blob from (a bulk download's archive), for an hour.
    pub fn object_url(&self, key: &str) -> String {
        self.public_bucket.get_object(Some(&self.credentials), key).sign(URL_TTL).to_string()
    }

    /// The size of a stored object other than a blob (a client's bundle), or `None` when nothing is there.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn object_size(&self, key: &str) -> Result<Option<u64>> {
        let url = self.bucket.head_object(Some(&self.credentials), key).sign(URL_TTL);
        let response =
            super::retry::send(|| self.http.head(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(refused(response.status(), format!("{key}: HTTP {}", response.status())));
        }
        let length = response.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
        Ok(Some(length.unwrap_or(0)))
    }

    /// Copy a stored object other than a blob (a client's bundle) into `file`, reading it in chunks, and return how
    /// many bytes it had: `None` when nothing is there, `Some(n)` with `n > max` as soon as it's longer than `max` (the
    /// copy stops there, so an object larger than it should be is never read whole).
    ///
    /// # Errors
    /// When the store can't be reached or refuses, or the file can't be written.
    pub async fn copy_object_to(&self, key: &str, file: &mut tokio::fs::File, max: u64) -> Result<Option<u64>> {
        use tokio::io::AsyncWriteExt;
        let url = self.bucket.get_object(Some(&self.credentials), key).sign(URL_TTL);
        let mut response =
            super::retry::send(|| self.http.get(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(refused(response.status(), format!("{key}: HTTP {}", response.status())));
        }
        if let Some(n) = response.content_length().filter(|n| *n > max) {
            return Ok(Some(n));
        }
        let mut read: u64 = 0;
        while let Some(chunk) = response.chunk().await.map_err(|e| unavailable(e.to_string()))? {
            read += chunk.len() as u64;
            if read > max {
                return Ok(Some(read));
            }
            file.write_all(&chunk).await.map_err(|e| error(e.to_string()))?;
        }
        file.flush().await.map_err(|e| error(e.to_string()))?;
        Ok(Some(read))
    }

    /// Delete a stored object other than a blob. Deleting one that isn't there succeeds.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn delete_object(&self, key: &str) -> Result<()> {
        let url = self.bucket.delete_object(Some(&self.credentials), key).sign(URL_TTL);
        let response =
            super::retry::send(|| self.http.delete(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            Err(refused(status, format!("deleting {key}: HTTP {status}")))
        }
    }

    /// Start a multipart upload to `key`, for an object written in parts as it's made (a bulk download).
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn start_multipart(&self, key: &str, content_type: &str) -> Result<Multipart> {
        let url = self.bucket.create_multipart_upload(Some(&self.credentials), key).sign(URL_TTL);
        let response = super::retry::send(|| self.http.post(url.clone()).header("content-type", content_type))
            .await
            .map_err(|e| unavailable(e.to_string()))?;
        if !response.status().is_success() {
            return Err(refused(response.status(), format!("starting upload of {key}: HTTP {}", response.status())));
        }
        let body = response.text().await.map_err(|e| error(e.to_string()))?;
        let parsed = rusty_s3::actions::CreateMultipartUpload::parse_response(&body)
            .map_err(|e| error(format!("starting upload of {key}: {e}")))?;
        Ok(Multipart {
            store: self.clone(),
            key: key.to_string(),
            upload_id: parsed.upload_id().to_string(),
            etags: vec![],
        })
    }

    /// Create the bucket if it doesn't exist (development and tests; production buckets are made by Terraform).
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn ensure_bucket(&self) -> Result<()> {
        let url = self.bucket.create_bucket(&self.credentials).sign(URL_TTL);
        // Not tried again (development and tests only): a store that isn't up fails at once.
        let response = self.http.put(url).send().await.map_err(|e| error(e.to_string()))?;
        let status = response.status();
        if !(status.is_success() || status.as_u16() == 409) {
            return Err(refused(status, format!("creating bucket: HTTP {status}")));
        }
        // A 409 can come while another caller is still creating the bucket (tests in one binary all start by making
        // it), and an upload straight after then gets NoSuchBucket: wait until the bucket answers.
        for _ in 0..100 {
            let url = self.bucket.head_bucket(Some(&self.credentials)).sign(URL_TTL);
            if self.http.head(url).send().await.is_ok_and(|r| r.status().is_success()) {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(error("the bucket still isn't there 10 s after creating it"))
    }

    /// The application's store (`S3_*`): one per application, from the container, so its HTTP connections belong to
    /// the application's runtime (each test has its own).
    ///
    /// # Errors
    /// When the endpoint or bucket can't be read.
    pub async fn current() -> Result<Self> {
        Ok(BlobStore::clone(&*laravel::resolve::<BlobStore>().await?))
    }
}

/// An upload in parts ([`BlobStore::start_multipart`]): every part but the last at least 5 MiB.
pub struct Multipart {
    store: BlobStore,
    key: String,
    upload_id: String,
    etags: Vec<String>,
}

impl Multipart {
    /// Upload the next part.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn part(&mut self, bytes: Vec<u8>) -> Result<()> {
        let number = u16::try_from(self.etags.len() + 1).map_err(|_| error("too many parts"))?;
        let url = self
            .store
            .bucket
            .upload_part(Some(&self.store.credentials), &self.key, number, &self.upload_id)
            .sign(URL_TTL);
        let bytes = bytes::Bytes::from(bytes);
        let response = super::retry::send(|| self.store.http.put(url.clone()).body(bytes.clone()))
            .await
            .map_err(|e| unavailable(e.to_string()))?;
        if !response.status().is_success() {
            return Err(refused(
                response.status(),
                format!("uploading part {number} of {}: HTTP {}", self.key, response.status()),
            ));
        }
        let etag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| error(format!("part {number} of {}: no ETag", self.key)))?;
        self.etags.push(etag.to_string());
        Ok(())
    }

    /// Finish the upload: the object appears.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn complete(self) -> Result<()> {
        let action = self.store.bucket.complete_multipart_upload(
            Some(&self.store.credentials),
            &self.key,
            &self.upload_id,
            self.etags.iter().map(String::as_str),
        );
        let url = action.sign(URL_TTL);
        let body = action.body();
        let response = super::retry::send(|| self.store.http.post(url.clone()).body(body.clone()))
            .await
            .map_err(|e| unavailable(e.to_string()))?;
        // A retried completion whose first try finished the upload (its answer lost) finds no upload: the object's there.
        let done = response.status().as_u16() == 404 && self.store.object_size(&self.key).await?.is_some();
        if !(response.status().is_success() || done) {
            return Err(refused(
                response.status(),
                format!("finishing upload of {}: HTTP {}", self.key, response.status()),
            ));
        }
        Ok(())
    }

    /// Give the upload up, so its parts don't stay in the bucket.
    pub async fn abort(self) {
        let url = self
            .store
            .bucket
            .abort_multipart_upload(Some(&self.store.credentials), &self.key, &self.upload_id)
            .sign(URL_TTL);
        if let Err(e) = super::retry::send(|| self.store.http.delete(url.clone())).await {
            tracing::warn!(key = %self.key, error = %e, "aborting a multipart upload failed");
        }
    }
}

/// A write under way ([`BlobStore::put_hashed`]): dropped, it takes its blob out of the store's map.
struct Done<'a> {
    store: &'a BlobStore,
    sha256: &'a str,
    cell: &'a Writing,
}

impl Drop for Done<'_> {
    fn drop(&mut self) {
        let mut writing = self.store.writing();
        if writing.get(self.sha256).is_some_and(|c| std::sync::Arc::ptr_eq(c, self.cell)) {
            writing.remove(self.sha256);
        }
    }
}

/// The store's factory: the container builds it once per application.
#[laravel::container::singleton]
async fn blob_store(config: laravel::config::Section<Storage>) -> laravel::Result<BlobStore> {
    BlobStore::new(&config)
}
