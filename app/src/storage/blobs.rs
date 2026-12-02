//! Content-addressed blob storage on S3 (R2 in production, MinIO in development). Blobs live at `blobs/<sha256>`.
//! Clients and renderers upload and download through presigned URLs, so bytes never pass through the app; the server
//! itself reads blobs (images to diff) the same way.

use std::time::Duration;

use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};

use crate::config::Storage;

/// A storage error, as a message.
fn error(message: impl Into<String>) -> laravel::Error {
    laravel::Error::msg(message)
}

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

#[derive(Clone)]
pub struct BlobStore {
    bucket: Bucket,
    public_bucket: Bucket,
    credentials: Credentials,
    http: reqwest::Client,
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
        let response = self.http.head(url).send().await.map_err(|e| error(e.to_string()))?;
        Ok(response.status().is_success())
    }

    /// The blob's bytes, checked against its SHA-256: a client uploads under the hash it declares, so bytes that don't
    /// match (another account's file put under someone else's hash) are never used.
    ///
    /// # Errors
    /// When the blob is missing, doesn't match its hash, or the store can't be reached.
    pub async fn get(&self, sha256: &str) -> Result<Vec<u8>> {
        let url = self.bucket.get_object(Some(&self.credentials), &key(sha256)?).sign(URL_TTL);
        let response = self.http.get(url).send().await.map_err(|e| error(e.to_string()))?;
        if !response.status().is_success() {
            return Err(error(format!("blob {sha256}: HTTP {}", response.status())));
        }
        if response.content_length().is_some_and(|n| n > MAX_BLOB_BYTES) {
            return Err(error(format!("blob {sha256}: larger than {MAX_BLOB_BYTES} bytes")));
        }
        let mut response = response;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| error(e.to_string()))? {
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
    /// read in chunks so a large PDF is never held whole; else `None`. An object that doesn't match is deleted, so the
    /// hash can be uploaded again. (Not the size a client declared: whoever registers a hash first declares it.)
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn verify(&self, sha256: &str) -> Result<Option<u64>> {
        use sha2::Digest;
        let url = self.bucket.get_object(Some(&self.credentials), &key(sha256)?).sign(URL_TTL);
        let mut response = self.http.get(url).send().await.map_err(|e| error(e.to_string()))?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(error(format!("blob {sha256}: HTTP {}", response.status())));
        }
        let limit = MAX_BLOB_BYTES;
        let mut hasher = sha2::Sha256::new();
        let mut read: u64 = 0;
        let mut too_big = response.content_length().is_some_and(|n| n > limit);
        while !too_big && let Some(chunk) = response.chunk().await.map_err(|e| error(e.to_string()))? {
            read += chunk.len() as u64;
            too_big = read > limit;
            hasher.update(&chunk);
        }
        if !too_big && hex::encode(hasher.finalize()) == sha256 {
            return Ok(Some(read));
        }
        self.delete(sha256).await?;
        Ok(None)
    }

    /// Store bytes under their SHA-256 and return it.
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn put(&self, bytes: Vec<u8>, content_type: &str) -> Result<String> {
        let sha256 = visualci_core::sha256_hex(&bytes);
        let url = self.bucket.put_object(Some(&self.credentials), &key(&sha256)?).sign(URL_TTL);
        let response = self
            .http
            .put(url)
            .header("content-type", content_type)
            .body(bytes)
            .send()
            .await
            .map_err(|e| error(e.to_string()))?;
        if !response.status().is_success() {
            return Err(error(format!("storing blob {sha256}: HTTP {}", response.status())));
        }
        Ok(sha256)
    }

    /// Delete the blob from the store. Deleting one that isn't there succeeds.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn delete(&self, sha256: &str) -> Result<()> {
        let url = self.bucket.delete_object(Some(&self.credentials), &key(sha256)?).sign(URL_TTL);
        let response = self.http.delete(url).send().await.map_err(|e| error(e.to_string()))?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            Err(error(format!("deleting blob {sha256}: HTTP {status}")))
        }
    }

    /// Create the bucket if it doesn't exist (development and tests; production buckets are made by Terraform).
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn ensure_bucket(&self) -> Result<()> {
        let url = self.bucket.create_bucket(&self.credentials).sign(URL_TTL);
        let response = self.http.put(url).send().await.map_err(|e| error(e.to_string()))?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 409 {
            Ok(())
        } else {
            Err(error(format!("creating bucket: HTTP {status}")))
        }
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

/// The store's factory: the container builds it once per application.
#[laravel::container::singleton]
async fn blob_store(config: laravel::config::Section<Storage>) -> laravel::Result<BlobStore> {
    BlobStore::new(&config)
}
