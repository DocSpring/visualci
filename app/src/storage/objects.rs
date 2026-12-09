//! Stored objects other than blobs, read and written whole by the server: the web app's built assets
//! ([`crate::http::assets`]).

use rusty_s3::S3Action;

use super::BlobStore;
use super::blobs::URL_TTL;
use super::errors::{refused, unavailable};

impl BlobStore {
    /// Store `bytes` at `key`, replacing anything there.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn put_object(&self, key: &str, bytes: bytes::Bytes, content_type: &str) -> laravel::Result<()> {
        let url = self.bucket.put_object(Some(&self.credentials), key).sign(URL_TTL);
        let response =
            super::retry::send(|| self.http.put(url.clone()).header("content-type", content_type).body(bytes.clone()))
                .await
                .map_err(|e| unavailable(e.to_string()))?;
        let status = response.status();
        if status.is_success() { Ok(()) } else { Err(refused(status, format!("storing {key}: HTTP {status}"))) }
    }

    /// Every object whose key starts with `prefix`, with its size: one listing, page by page (1,000 keys a page).
    ///
    /// # Errors
    /// When the store can't be reached or refuses, or its answer isn't a listing.
    pub async fn sizes_under(&self, prefix: &str) -> laravel::Result<std::collections::HashMap<String, u64>> {
        let mut sizes = std::collections::HashMap::new();
        let mut after: Option<String> = None;
        loop {
            let mut list = self.bucket.list_objects_v2(Some(&self.credentials));
            list.with_prefix(prefix);
            if let Some(token) = &after {
                list.with_continuation_token(token.clone());
            }
            let url = list.sign(URL_TTL);
            let response =
                super::retry::send(|| self.http.get(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
            let status = response.status();
            if !status.is_success() {
                return Err(refused(status, format!("listing {prefix}: HTTP {status}")));
            }
            let text = response.text().await.map_err(|e| unavailable(e.to_string()))?;
            let page = rusty_s3::actions::ListObjectsV2::parse_response(&text)
                .map_err(|e| laravel::Error::msg(format!("listing {prefix}: {e}")))?;
            sizes.extend(page.contents.into_iter().map(|c| (c.key, c.size.unwrap_or(0))));
            match page.next_continuation_token {
                Some(token) => after = Some(token),
                None => return Ok(sizes),
            }
        }
    }

    /// The object at `key`, or `None` when nothing is there. For small objects only: it's read whole.
    ///
    /// # Errors
    /// When the store can't be reached or refuses.
    pub async fn get_object(&self, key: &str) -> laravel::Result<Option<bytes::Bytes>> {
        let url = self.bucket.get_object(Some(&self.credentials), key).sign(URL_TTL);
        let response =
            super::retry::send(|| self.http.get(url.clone())).await.map_err(|e| unavailable(e.to_string()))?;
        let status = response.status();
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(refused(status, format!("{key}: HTTP {status}")));
        }
        Ok(Some(response.bytes().await.map_err(|e| unavailable(e.to_string()))?))
    }
}
