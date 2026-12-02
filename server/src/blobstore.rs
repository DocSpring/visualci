//! Content-addressed blob storage on S3 (R2 in production, MinIO in development). Blobs live at `blobs/<sha256>`.
//! Clients and renderers upload and download through presigned URLs, so bytes never pass through the app; the server
//! itself reads blobs (images to diff) the same way.

use std::time::Duration;

use loco_rs::prelude::*;
use rusty_s3::{Bucket, Credentials, S3Action, UrlStyle};

use crate::settings::StorageSettings;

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

pub fn key(sha256: &str) -> String {
    format!("blobs/{sha256}")
}

impl BlobStore {
    /// # Errors
    /// When an endpoint isn't a URL.
    pub fn new(settings: &StorageSettings) -> Result<Self> {
        let bucket = |endpoint: &str| -> Result<Bucket> {
            let url = endpoint.parse().map_err(|e| Error::string(&format!("storage endpoint {endpoint}: {e}")))?;
            Bucket::new(url, UrlStyle::Path, settings.bucket.clone(), settings.region.clone())
                .map_err(|e| Error::string(&format!("storage bucket: {e}")))
        };
        Ok(Self {
            bucket: bucket(&settings.endpoint)?,
            public_bucket: bucket(settings.public_endpoint.as_deref().unwrap_or(&settings.endpoint))?,
            credentials: Credentials::new(settings.access_key_id.clone(), settings.secret_access_key.clone()),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .build()
                .map_err(|e| Error::string(&e.to_string()))?,
        })
    }

    /// A URL a client can PUT the blob's bytes to. The client sends `Content-Type: content_type`.
    pub fn upload_url(&self, sha256: &str) -> String {
        self.public_bucket.put_object(Some(&self.credentials), &key(sha256)).sign(UPLOAD_TTL).to_string()
    }

    /// A URL a browser or renderer can GET the blob from.
    pub fn download_url(&self, sha256: &str) -> String {
        self.public_bucket.get_object(Some(&self.credentials), &key(sha256)).sign(URL_TTL).to_string()
    }

    /// A URL that keeps working for a week, for images embedded in a pull request comment or anywhere else VisualCI
    /// can't hand out a fresh one.
    pub fn embed_url(&self, sha256: &str) -> String {
        self.public_bucket.get_object(Some(&self.credentials), &key(sha256)).sign(EMBED_TTL).to_string()
    }

    /// Whether the blob is in the bucket.
    ///
    /// # Errors
    /// When the store can't be reached.
    pub async fn exists(&self, sha256: &str) -> Result<bool> {
        let url = self.bucket.head_object(Some(&self.credentials), &key(sha256)).sign(URL_TTL);
        let response = self.http.head(url).send().await.map_err(|e| Error::string(&e.to_string()))?;
        Ok(response.status().is_success())
    }

    /// The blob's bytes, checked against its SHA-256: a client uploads under the hash it declares, so bytes that don't
    /// match (another account's file put under someone else's hash) are never used.
    ///
    /// # Errors
    /// When the blob is missing, doesn't match its hash, or the store can't be reached.
    pub async fn get(&self, sha256: &str) -> Result<Vec<u8>> {
        let url = self.bucket.get_object(Some(&self.credentials), &key(sha256)).sign(URL_TTL);
        let response = self.http.get(url).send().await.map_err(|e| Error::string(&e.to_string()))?;
        if !response.status().is_success() {
            return Err(Error::string(&format!("blob {sha256}: HTTP {}", response.status())));
        }
        if response.content_length().is_some_and(|n| n > MAX_BLOB_BYTES) {
            return Err(Error::string(&format!("blob {sha256}: larger than {MAX_BLOB_BYTES} bytes")));
        }
        let mut response = response;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| Error::string(&e.to_string()))? {
            if bytes.len() + chunk.len() > MAX_BLOB_BYTES as usize {
                return Err(Error::string(&format!("blob {sha256}: larger than {MAX_BLOB_BYTES} bytes")));
            }
            bytes.extend_from_slice(&chunk);
        }
        if visualci_core::sha256_hex(&bytes) != sha256 {
            return Err(Error::string(&format!("blob {sha256}: its bytes don't match its SHA-256")));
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
        let url = self.bucket.get_object(Some(&self.credentials), &key(sha256)).sign(URL_TTL);
        let mut response = self.http.get(url).send().await.map_err(|e| Error::string(&e.to_string()))?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(Error::string(&format!("blob {sha256}: HTTP {}", response.status())));
        }
        let limit = MAX_BLOB_BYTES;
        let mut hasher = sha2::Sha256::new();
        let mut read: u64 = 0;
        let mut too_big = response.content_length().is_some_and(|n| n > limit);
        while !too_big && let Some(chunk) = response.chunk().await.map_err(|e| Error::string(&e.to_string()))? {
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
        let url = self.bucket.put_object(Some(&self.credentials), &key(&sha256)).sign(URL_TTL);
        let response = self
            .http
            .put(url)
            .header("content-type", content_type)
            .body(bytes)
            .send()
            .await
            .map_err(|e| Error::string(&e.to_string()))?;
        if !response.status().is_success() {
            return Err(Error::string(&format!("storing blob {sha256}: HTTP {}", response.status())));
        }
        Ok(sha256)
    }

    /// Delete the blob from the store. Deleting one that isn't there succeeds.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn delete(&self, sha256: &str) -> Result<()> {
        let url = self.bucket.delete_object(Some(&self.credentials), &key(sha256)).sign(URL_TTL);
        let response = self.http.delete(url).send().await.map_err(|e| Error::string(&e.to_string()))?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            Err(Error::string(&format!("deleting blob {sha256}: HTTP {status}")))
        }
    }

    /// A URL a browser or client can GET a stored object other than a blob from (a bulk download), for an hour.
    pub fn object_url(&self, key: &str) -> String {
        self.public_bucket.get_object(Some(&self.credentials), key).sign(URL_TTL).to_string()
    }

    /// Delete a stored object other than a blob. Deleting one that isn't there succeeds.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn delete_object(&self, key: &str) -> Result<()> {
        let url = self.bucket.delete_object(Some(&self.credentials), key).sign(URL_TTL);
        let response = self.http.delete(url).send().await.map_err(|e| Error::string(&e.to_string()))?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            Err(Error::string(&format!("deleting {key}: HTTP {status}")))
        }
    }

    /// Start a multipart upload to `key`, for an object written in parts as it's made (a bulk download).
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn start_multipart(&self, key: &str, content_type: &str) -> Result<Multipart> {
        let url = self.bucket.create_multipart_upload(Some(&self.credentials), key).sign(URL_TTL);
        let response = self
            .http
            .post(url)
            .header("content-type", content_type)
            .send()
            .await
            .map_err(|e| Error::string(&e.to_string()))?;
        if !response.status().is_success() {
            return Err(Error::string(&format!("starting upload of {key}: HTTP {}", response.status())));
        }
        let body = response.text().await.map_err(|e| Error::string(&e.to_string()))?;
        let parsed = rusty_s3::actions::CreateMultipartUpload::parse_response(&body)
            .map_err(|e| Error::string(&format!("starting upload of {key}: {e}")))?;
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
        let response = self.http.put(url).send().await.map_err(|e| Error::string(&e.to_string()))?;
        let status = response.status();
        if status.is_success() || status.as_u16() == 409 {
            Ok(())
        } else {
            Err(Error::string(&format!("creating bucket: HTTP {status}")))
        }
    }

    /// The shared store, set up in `App::after_context`.
    ///
    /// # Errors
    /// When the app wasn't booted through `App`.
    pub fn from_context(ctx: &AppContext) -> Result<Self> {
        ctx.shared_store.get::<Self>().ok_or_else(|| Error::string("BlobStore isn't in the shared store"))
    }
}

/// An object being uploaded in parts. Every part but the last must be at least 5 MiB.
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
        let number = u16::try_from(self.etags.len() + 1).map_err(|_| Error::string("too many parts"))?;
        let url = self
            .store
            .bucket
            .upload_part(Some(&self.store.credentials), &self.key, number, &self.upload_id)
            .sign(URL_TTL);
        let response = self.store.http.put(url).body(bytes).send().await.map_err(|e| Error::string(&e.to_string()))?;
        if !response.status().is_success() {
            return Err(Error::string(&format!("uploading part {number} of {}: HTTP {}", self.key, response.status())));
        }
        let etag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| Error::string(&format!("part {number} of {}: no ETag", self.key)))?;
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
        let response = self.store.http.post(url).body(body).send().await.map_err(|e| Error::string(&e.to_string()))?;
        if !response.status().is_success() {
            return Err(Error::string(&format!("finishing upload of {}: HTTP {}", self.key, response.status())));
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
        if let Err(e) = self.store.http.delete(url).send().await {
            tracing::warn!(key = %self.key, error = %e, "aborting a multipart upload failed");
        }
    }
}
