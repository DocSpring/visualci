//! Tests of [`super`]: the store busy, then not.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::storage::BlobStore;

/// A store that answers request N with `statuses[N]` (then 200, with `body`), a 429's with `Retry-After: 0`; and how
/// many requests it has had.
fn store(statuses: Vec<u16>, body: &'static [u8]) -> (BlobStore, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
    let endpoint = format!("http://{}", listener.local_addr().expect("its address"));
    let seen = Arc::new(AtomicUsize::new(0));
    let count = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("the stream"));
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap_or(0);
                }
            }
            let mut sent = vec![0; length];
            let _ = reader.read_exact(&mut sent);
            let n = count.fetch_add(1, Ordering::SeqCst);
            let status = statuses.get(n).copied().unwrap_or(200);
            let extra = if status == 429 { "Retry-After: 0\r\n" } else { "" };
            let reply = if status == 200 { body } else { b"" };
            let head =
                format!("HTTP/1.1 {status} X\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", reply.len());
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(reply);
        }
    });
    let settings = crate::config::Storage {
        endpoint,
        public_endpoint: None,
        bucket: "visualci".into(),
        region: "auto".into(),
        access_key_id: "visualci".into(),
        secret_access_key: "visualci-dev-secret".into(),
    };
    (BlobStore::new(&settings).expect("a store"), seen)
}

#[tokio::test]
async fn a_busy_store_is_tried_again_and_a_write_and_a_read_go_through() {
    let (blobs, seen) = store(vec![429, 503], b"");
    blobs.put(b"hello".to_vec(), "text/plain").await.expect("the write went through");
    assert_eq!(seen.load(Ordering::SeqCst), 3, "429, 503, then 200");

    let sha = visualci_core::sha256_hex(b"hello");
    let (blobs, seen) = store(vec![429], b"hello");
    assert_eq!(blobs.get(&sha).await.expect("the read went through"), b"hello");
    assert_eq!(seen.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_store_busy_every_time_fails_after_the_last_try() {
    let (blobs, seen) = store(vec![429; 20], b"");
    let e = blobs.put(b"hello".to_vec(), "text/plain").await.unwrap_err();
    assert!(e.to_string().contains("HTTP 429"), "{e}");
    assert_eq!(seen.load(Ordering::SeqCst), 2 * TRIES as usize, "every write, then every look for the blob");
    assert!(crate::domain::outage::store_unavailable(&e), "the store's outage: tried again later");
    // A read failing every time is the store's outage too (R2's 500s, 7 Dec 2026)
    let (blobs, _) = store(vec![500; 20], b"");
    let e = blobs.get(&"a".repeat(64)).await.unwrap_err();
    assert!(e.to_string().contains("HTTP 500") && crate::domain::outage::store_unavailable(&e), "{e}");
    // Not found isn't busy: tried once, and the blob's own failure
    let (blobs, seen) = store(vec![404], b"");
    let e = blobs.get(&"a".repeat(64)).await.unwrap_err();
    assert!(!crate::domain::outage::store_unavailable(&e), "{e}");
    assert_eq!(seen.load(Ordering::SeqCst), 1);
}

#[test]
fn each_wait_is_longer_and_retry_after_is_honoured_up_to_the_longest() {
    let first = wait(1, None);
    assert!(first >= FIRST_WAIT && first <= FIRST_WAIT * 3 / 2, "{first:?}");
    let third = wait(3, None);
    assert!(third >= FIRST_WAIT * 4 && third <= FIRST_WAIT * 6, "{third:?}");
    assert_eq!(wait(30, None), LONGEST_WAIT);
    assert_eq!(wait(1, Some(Duration::from_secs(3))), Duration::from_secs(3));
    assert_eq!(wait(1, Some(Duration::from_secs(3600))), LONGEST_WAIT);
}

#[tokio::test]
async fn a_write_refused_every_time_counts_when_the_blob_is_there_with_its_bytes() {
    // R2 limits writes to one key: another process's write of the same bytes can keep this one refused.
    let (blobs, seen) = store(vec![429; TRIES as usize], b"hello");
    blobs.put(b"hello".to_vec(), "text/plain").await.expect("the blob is there");
    assert_eq!(seen.load(Ordering::SeqCst), TRIES as usize + 1, "every write, then one read");

    // Other bytes under the hash (put through an upload URL) aren't the blob: deleted, and the write fails.
    let (blobs, seen) = store(vec![429; TRIES as usize], b"junk");
    let e = blobs.put(b"hello".to_vec(), "text/plain").await.unwrap_err();
    assert!(e.to_string().contains("HTTP 429"), "{e}");
    assert_eq!(seen.load(Ordering::SeqCst), TRIES as usize + 2, "every write, a read, and the delete");
}

#[tokio::test]
async fn writes_of_the_same_bytes_at_once_make_one_request() {
    let (blobs, seen) = store(vec![], b"");
    let other = blobs.clone();
    let (a, b) = tokio::join!(blobs.put(b"hello".to_vec(), "text/plain"), other.put(b"hello".to_vec(), "text/plain"));
    assert_eq!(a.expect("the write"), b.expect("the second caller's answer"));
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    // Once it's done, a write goes to the store again.
    blobs.put(b"hello".to_vec(), "text/plain").await.expect("the write");
    assert_eq!(seen.load(Ordering::SeqCst), 2);
}
