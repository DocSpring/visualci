//! Tests of `client::upload`.

use super::*;
use std::io::Write;

use crate::client::tests::{api_client, counting_server};

/// A storage server for one test: answers each PUT with the next status in `statuses` (then 200), and counts
/// them.
fn store(statuses: Vec<u16>) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let (url, seen) = counting_server(statuses, |mut stream, status| {
        write!(stream, "HTTP/1.1 {status} X\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .unwrap();
    });
    (format!("{url}/blob"), seen)
}

fn client() -> Client {
    Client { api_url: String::new(), token: String::new(), project: None, http: reqwest::blocking::Client::new() }
}

#[test]
fn a_refused_upload_is_tried_again() {
    let (url, seen) = store(vec![429, 503]);
    client().put_blob(&url, "image/png", b"png").unwrap();
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 3);
}

#[test]
fn an_upload_refused_six_times_fails() {
    let (url, seen) = store(vec![429; 10]);
    let error = client().put_blob(&url, "image/png", b"png").unwrap_err();
    assert!(error.to_string().contains("429"), "{error}");
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 6);
}

/// A VisualCI server and its store for one test: `POST /api/v1/builds/b1/snapshots` answers an upload URL for
/// every snapshot, as the server does for each whose file it lacks (identical files get the same URL), and each
/// `PUT` to the store is answered with the next status in `statuses` (then 200). Counts the PUTs.
fn server_and_store(statuses: Vec<u16>) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    server_and_store_with(statuses, false).0
}

/// [`server_and_store`], whose server takes bundles (`bundles`; otherwise a bundle request fails the test).
/// Also returns the last bundle PUT to the store.
#[allow(clippy::type_complexity)]
fn server_and_store_with(
    statuses: Vec<u16>,
    bundles: bool,
) -> ((String, std::sync::Arc<std::sync::atomic::AtomicUsize>), std::sync::Arc<std::sync::Mutex<Vec<u8>>>) {
    use std::io::{BufRead, BufReader, Read};
    let last_bundle = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = last_bundle.clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let puts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (count, base, statuses) = (puts.clone(), url.clone(), std::sync::Arc::new(statuses));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let (count, base, statuses, kept) = (count.clone(), base.clone(), statuses.clone(), kept.clone());
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let respond = |stream: &mut std::net::TcpStream, status: u16, body: &str| {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                };
                if first.starts_with("POST /api/v1/builds/b1/bundles/bu1/complete ") {
                    return respond(&mut stream, 200, r#"{"id":"bu1","state":"uploaded"}"#);
                }
                if first.starts_with("POST /api/v1/builds/b1/bundles ") {
                    assert!(bundles, "this test's server takes no bundles");
                    let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    assert!(request["compressed_size"].as_u64().unwrap() > 0, "{request}");
                    let answer = json!({ "id": "bu1", "upload_url": format!("{base}/bundles/bu1") });
                    return respond(&mut stream, 200, &answer.to_string());
                }
                if first.starts_with("PUT /bundles/") {
                    *kept.lock().unwrap() = body.clone();
                }
                if first.starts_with("PUT ") {
                    let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let status = statuses.get(n).copied().unwrap_or(200);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                    );
                    return;
                }
                assert!(first.starts_with("POST /api/v1/builds/b1/snapshots "), "{first}");
                let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                let answers: Vec<_> = request["snapshots"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| {
                        json!({
                            "name": s["name"], "platform": s["platform"], "content_type": s["content_type"],
                            // As the server: no upload for a failure, which has no file.
                            "upload_url": s["sha256"].as_str().map(|sha| format!("{base}/blobs/{sha}")),
                        })
                    })
                    .collect();
                let body = json!({ "snapshots": answers }).to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    ((url, puts), last_bundle)
}

/// `count` text files with the same content, as snapshots.
fn identical_files(dir: &std::path::Path, count: usize) -> Vec<Snapshot> {
    std::fs::create_dir_all(dir).unwrap();
    (0..count)
        .map(|i| {
            let path = dir.join(format!("sample-{i:02}.txt"));
            std::fs::write(&path, "the same text in every file\n").unwrap();
            Snapshot {
                name: format!("sample-{i:02}"),
                platform: "linux".into(),
                path,
                threshold: None,
                engine: None,
                format: None,
                content: None,
                ignore: None,
                meta: None,
                error: None,
                kind: None,
            }
        })
        .collect()
}

#[test]
fn identical_files_are_uploaded_once() {
    let dir = std::env::temp_dir().join(format!("visualci-same-{}", std::process::id()));
    let (url, puts) = server_and_store(Vec::new());
    let (registered, uploaded) = api_client(&url).add_snapshots("b1", &identical_files(&dir, 20)).unwrap();
    assert_eq!((registered, uploaded), (20, 1));
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `count` text files, each with its own content, as snapshots.
fn distinct_files(dir: &std::path::Path, count: usize) -> Vec<Snapshot> {
    let snapshots = identical_files(dir, count);
    for (i, s) in snapshots.iter().enumerate() {
        std::fs::write(&s.path, format!("file {i}\n")).unwrap();
    }
    snapshots
}

#[test]
fn many_new_files_go_as_one_bundle_named_by_their_hashes() {
    let dir = std::env::temp_dir().join(format!("visualci-bundle-{}", std::process::id()));
    let ((url, puts), bundle) = server_and_store_with(Vec::new(), true);
    let count = BUNDLE_MIN_FILES + 1;
    let (registered, uploaded) = api_client(&url).add_snapshots("b1", &distinct_files(&dir, count)).unwrap();
    assert_eq!((registered, uploaded), (count, count));
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 1, "one PUT for the bundle");
    let mut names = Vec::new();
    let limits =
        visualci_core::bundle::Limits { max_entries: count, max_entry_bytes: 1 << 20, max_total_bytes: 1 << 24 };
    visualci_core::bundle::for_each_file::<()>(bundle.lock().unwrap().as_slice(), limits, |name, bytes| {
        assert_eq!(name, visualci_core::sha256_hex(&bytes), "named by its hash");
        names.push(name.to_string());
        Ok(())
    })
    .unwrap();
    assert_eq!(names.len(), count);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_failure_is_sent_with_its_message_and_no_file() {
    let failure = Snapshot {
        name: "invoices/acme".into(),
        platform: String::new(),
        path: PathBuf::from("/no/such/file.pdf"),
        threshold: None,
        engine: None,
        format: None,
        content: None,
        ignore: None,
        meta: None,
        error: Some("AttributeError: boom".into()),
        kind: None,
    };
    let (params, bytes) = registration(&failure).unwrap();
    assert_eq!(
        params,
        json!({ "name": "invoices/acme", "platform": "", "kind": "document", "error": "AttributeError: boom" })
    );
    assert!(bytes.is_empty(), "nothing is read or uploaded");
    let (url, puts) = server_and_store(Vec::new());
    let (registered, uploaded) = api_client(&url).add_snapshots("b1", &[failure]).unwrap();
    assert_eq!((registered, uploaded), (1, 0));
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn an_empty_file_is_sent_as_a_failed_snapshot_and_the_rest_upload() {
    let dir = std::env::temp_dir().join(format!("visualci-empty-{}", std::process::id()));
    let mut snapshots = distinct_files(&dir, 2);
    let empty = dir.join("issue252.pdf");
    std::fs::write(&empty, b"").unwrap();
    snapshots.push(Snapshot { name: "issue252".into(), path: empty, ..snapshots[0].clone() });
    let marked = empty_as_failed(&snapshots);
    assert!(marked[..2].iter().all(|s| s.error.is_none()));
    assert!(marked[2].error.as_deref().is_some_and(|e| e.contains("empty (0 bytes)") && e.contains("issue252.pdf")));
    assert_eq!(marked[2].kind.as_deref(), Some("document"));
    let shot = dir.join("home.png");
    std::fs::write(&shot, b"").unwrap();
    let framework = Snapshot { name: "suite/empty".into(), content: Some(Vec::new()), ..snapshots[0].clone() };
    let more = empty_as_failed(&[Snapshot { name: "home".into(), path: shot, ..snapshots[0].clone() }, framework]);
    assert_eq!(more[0].kind.as_deref(), Some("image"), "from the file's extension, not the name");
    assert_eq!(more[1].kind.as_deref(), Some("text"));
    assert!(more[1].error.as_deref().is_some_and(|e| e.contains("content is empty")));
    let (url, puts) = server_and_store(Vec::new());
    let (registered, uploaded) = api_client(&url).add_snapshots("b1", &snapshots).unwrap();
    assert_eq!((registered, uploaded), (3, 2));
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_failures_kind_comes_from_its_name_unless_given() {
    assert_eq!(failure_kind("home/desktop.PNG", None), "image");
    assert_eq!(failure_kind("api/orders.json", None), "text");
    assert_eq!(failure_kind("invoices/acme", None), "document");
    assert_eq!(failure_kind("invoices/acme.pdf", None), "document");
    assert_eq!(failure_kind("home/desktop", Some("image")), "image");
}

#[test]
fn an_upload_the_store_refuses_once_succeeds_on_a_retry() {
    let dir = std::env::temp_dir().join(format!("visualci-retry-{}", std::process::id()));
    let (url, puts) = server_and_store(vec![429]);
    let (_, uploaded) = api_client(&url).add_snapshots("b1", &identical_files(&dir, 3)).unwrap();
    assert_eq!(uploaded, 1);
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_upload_the_store_keeps_refusing_fails_naming_the_file() {
    let dir = std::env::temp_dir().join(format!("visualci-refused-{}", std::process::id()));
    let (url, puts) = server_and_store(vec![429; 10]);
    let error = api_client(&url).add_snapshots("b1", &identical_files(&dir, 3)).unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("sample-00.txt"), "{message}");
    assert!(message.contains("6 times") && message.contains("429"), "{message}");
    assert_eq!(puts.load(std::sync::atomic::Ordering::SeqCst), 6);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_bad_request_is_not_tried_again() {
    let (url, seen) = store(vec![403]);
    assert!(client().put_blob(&url, "image/png", b"png").is_err());
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn parallel_registrations_match_the_sequential_ones() {
    let dir = std::env::temp_dir().join(format!("visualci-par-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let snap = |name: &str, path: std::path::PathBuf, content: Option<Vec<u8>>| Snapshot {
        name: name.into(),
        platform: "linux".into(),
        path,
        threshold: Some(0.1),
        engine: None,
        format: None,
        content,
        ignore: None,
        meta: None,
        error: None,
        kind: None,
    };
    let mut snaps = Vec::new();
    for i in 0..40u32 {
        let img = image::RgbaImage::from_fn(64, 48, |x, y| {
            image::Rgba([(x * i) as u8, (y + i) as u8, (x ^ y ^ i) as u8, 255])
        });
        let path = dir.join(format!("shot-{i}.png"));
        img.save(&path).unwrap();
        snaps.push(snap(&format!("shot-{i}"), path, None));
        if i % 7 == 0 {
            let text = dir.join(format!("data-{i}.json"));
            std::fs::write(&text, format!("{{\"i\": {i}}}")).unwrap();
            snaps.push(snap(&format!("data-{i}"), text, None));
            snaps.push(snap(&format!("inline-{i}"), dir.join("x.snap"), Some(format!("v{i}").into_bytes())));
        }
    }
    let sequential: Vec<_> = snaps.iter().map(|s| registration(s).unwrap()).collect();
    let parallel = registrations(&snaps).unwrap();
    assert_eq!(parallel, sequential);
    // Distinct images got distinct hashes, so the order really was checked.
    assert_ne!(parallel[0].0["sha256"], parallel[1].0["sha256"]);
    // Images go by their hash alone, undecoded; texts keep their fingerprint.
    assert!(parallel[0].0.get("fingerprint").is_none(), "{}", parallel[0].0);
    assert!(parallel.iter().any(|(p, _)| p["kind"] == "text" && p["fingerprint"].is_string()));

    // The first failing snapshot's error, as the sequential loop gave.
    snaps.insert(5, snap("missing-a", dir.join("missing-a.png"), None));
    snaps.push(snap("missing-b", dir.join("missing-b.png"), None));
    let err = format!("{:#}", registrations(&snaps).unwrap_err());
    assert!(err.contains("missing-a.png"), "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// An Office document is a document, with its parts' fingerprint and its format's content type; the same bytes under
/// another name, or a file named .docx that isn't a ZIP archive, aren't (sc-12360).
#[test]
fn an_office_document_is_a_document_fingerprinted_by_its_parts() {
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, contents) in [("[Content_Types].xml", "<Types/>"), ("word/document.xml", "<w:t>Total</w:t>")] {
        out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(contents.as_bytes()).unwrap();
    }
    let docx = out.finish().unwrap().into_inner();
    let (kind, fingerprint, content_type) = classify(Path::new("out/report.docx"), &docx).unwrap();
    assert_eq!((kind, content_type), ("document", visualci_core::office::FORMATS[0].1));
    assert_eq!(fingerprint, Some(visualci_core::office::fingerprint(&docx)));
    assert_eq!(classify(Path::new("out/report.docx"), b"not a zip").unwrap().0, "text");
}
