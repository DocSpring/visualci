//! Multipart uploads to the blob store: an object written in parts as it's made (a bulk download).

use rusty_s3::S3Action;

use super::blobs::{BlobStore, URL_TTL};
use super::errors::{error, refused, unavailable};

type Result<T> = laravel::Result<T>;

impl BlobStore {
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
