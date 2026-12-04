//! Blob storage (S3: RustFS or MinIO in tests) and page texts.

use app::storage::texts;
use app::testing::fixtures;
use laravel::testing::prelude::*;

#[laravel::test]
async fn texts_are_stored_once_by_hash(_app: Application) -> laravel::Result<()> {
    let shas = texts::store(&["page one", "page two", "page one"]).await?;
    assert_eq!(shas[0], shas[2]);
    assert_eq!(shas[0], texts::sha("page one"));
    let count: Option<i64> = laravel::db::query!("SELECT COUNT(*) FROM texts").scalar().await?;
    assert_eq!(count, Some(2));
    let loaded = texts::load(&shas).await?;
    assert_eq!(loaded[&shas[1]], "page two");
    // Storing them again changes nothing.
    texts::store(&["page two"]).await?;
    let count: Option<i64> = laravel::db::query!("SELECT COUNT(*) FROM texts").scalar().await?;
    assert_eq!(count, Some(2));
    Ok(())
}

#[laravel::test]
async fn blobs_round_trip_and_are_checked_by_hash(_app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let sha = store.put(b"hello blob".to_vec(), "text/plain").await?;
    assert_eq!(store.get(&sha).await?, b"hello blob");
    assert!(store.exists(&sha).await?);
    assert_eq!(store.verify(&sha).await?, Some(10));
    assert!(store.upload_url(&sha)?.contains(&format!("blobs/{sha}")));
    store.delete(&sha).await?;
    assert!(!store.exists(&sha).await?);
    Ok(())
}

#[laravel::test]
async fn only_a_sha256_names_a_blob(_app: Application) -> laravel::Result<()> {
    use app::storage::blobs::{key, valid_sha256};
    let good = "a".repeat(64);
    assert_eq!(key(&good)?, format!("blobs/{good}"));
    for bad in ["../x", "a?b", &"A".repeat(64), &"a".repeat(63), &format!("{}/", "a".repeat(63)), ""] {
        assert!(!valid_sha256(bad), "{bad:?}");
        assert!(key(bad).is_err(), "{bad:?}");
    }
    let store = fixtures::blob_store().await?;
    assert!(store.upload_url("../x").is_err(), "no presigned URL for another key");
    assert!(store.get("a?b").await.is_err());
    Ok(())
}

/// A store that answers every request with `status` and records each request's method, standing in for an object a
/// read can't see for a moment (a transient 404) or a store that's failing.
fn stub_store(status: &'static str) -> (app::storage::BlobStore, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let methods = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = methods.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            heard.lock().unwrap().push(line.split(' ').next().unwrap_or_default().to_string());
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                    break;
                }
            }
            let _ = (&stream)
                .write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
        }
    });
    let settings = app::config::Storage {
        endpoint,
        public_endpoint: None,
        bucket: "stub".into(),
        region: "auto".into(),
        access_key_id: "stub".into(),
        secret_access_key: "stub".into(),
    };
    (app::storage::BlobStore::new(&settings).unwrap(), methods)
}

/// Blobs are shared by every project. A read that finds nothing (an upload still landing, a store that answers 404
/// for a moment) deletes nothing: another build's bytes may be there, or about to be (sc-9380).
#[laravel::test]
async fn a_blob_a_check_cant_find_is_never_deleted(_app: Application) -> laravel::Result<()> {
    let (store, methods) = stub_store("404 Not Found");
    assert_eq!(store.verify(&"a".repeat(64)).await?, None, "not uploaded yet");
    assert_eq!(*methods.lock().unwrap(), ["GET"], "read, never deleted");
    Ok(())
}

/// Bytes that don't match their hash are deleted, so the real file can be uploaded under it; the right bytes stay.
#[laravel::test]
async fn a_blob_whose_bytes_dont_match_its_hash_is_deleted_and_a_shared_one_survives(
    _app: Application,
) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let shared = store.put(b"another project's baseline".to_vec(), "image/png").await?;
    let claimed = visualci_core::sha256_hex(b"the real file");
    let put =
        reqwest::Client::new().put(store.upload_url(&claimed)?).body(b"someone else's bytes".to_vec()).send().await;
    assert!(put.map_err(|e| laravel::Error::msg(e.to_string()))?.status().is_success());
    assert_eq!(store.verify(&claimed).await?, None);
    assert!(!store.exists(&claimed).await?, "the wrong bytes are gone");
    assert_eq!(store.verify(&shared).await?, Some(26));
    assert!(store.exists(&shared).await?, "the shared blob stays");
    Ok(())
}
