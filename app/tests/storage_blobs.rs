//! Blob storage (S3: RustFS or MinIO in tests) and page texts.

use app::storage::{BlobStore, texts};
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
    let store = BlobStore::current()?;
    store.ensure_bucket().await?;
    let sha = store.put(b"hello blob".to_vec(), "text/plain").await?;
    assert_eq!(store.get(&sha).await?, b"hello blob");
    assert!(store.exists(&sha).await?);
    assert_eq!(store.verify(&sha).await?, Some(10));
    assert!(store.upload_url(&sha).contains(&format!("blobs/{sha}")));
    store.delete(&sha).await?;
    assert!(!store.exists(&sha).await?);
    Ok(())
}
