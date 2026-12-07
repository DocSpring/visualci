//! Reading a blob (`BlobStore::get`) holds the blob once: its buffer is sized from the store's Content-Length, not
//! grown by doubling, which briefly held a 64 MiB file in 128 MiB (sc-10076).
//!
//! Its own test binary: the allocator below counts every allocation in the process, and this is its only test.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, layout, new_size) };
        if !q.is_null() {
            if new_size >= layout.size() {
                let live = LIVE.fetch_add(new_size - layout.size(), Ordering::Relaxed) + new_size - layout.size();
                PEAK.fetch_max(live, Ordering::Relaxed);
            } else {
                LIVE.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MIB: usize = 1024 * 1024;

/// A store that answers one GET with `body`, its Content-Length set, as S3 does.
fn serve(body: Arc<Vec<u8>>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
    let address = listener.local_addr().expect("its address");
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a connection");
        let mut request = [0u8; 8192];
        let mut read = 0;
        while !request[..read].windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut request[read..]).expect("the request");
            assert!(n > 0, "the client closed before sending its request");
            read += n;
        }
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).expect("the head");
        for chunk in body.chunks(64 * 1024) {
            stream.write_all(chunk).expect("the body");
        }
    });
    format!("http://{address}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_blob_is_read_into_a_buffer_of_its_size() {
    // 40 MiB: doubling would reserve 64 MiB for it.
    let body: Vec<u8> = (0..40 * MIB).map(|i| (i % 251) as u8).collect();
    let sha = visualci_core::sha256_hex(&body);
    let body = Arc::new(body);
    let store = app::storage::BlobStore::new(&app::config::Storage {
        endpoint: serve(body.clone()),
        public_endpoint: None,
        bucket: "visualci".into(),
        region: "auto".into(),
        access_key_id: "visualci".into(),
        secret_access_key: "visualci-dev-secret".into(),
    })
    .expect("a store");

    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let read = store.get(&sha).await.expect("the blob");
    let peak = PEAK.load(Ordering::SeqCst) - before;
    eprintln!("a 40 MiB blob: peak {} MiB", peak / MIB);
    assert_eq!(read.len(), body.len());
    assert!(read.capacity() < read.len() + MIB, "capacity {} for {} bytes", read.capacity(), read.len());
    // The blob, plus the HTTP client's buffers.
    assert!(peak < 40 * MIB + 4 * MIB, "peak {} MiB", peak / MIB);
}
