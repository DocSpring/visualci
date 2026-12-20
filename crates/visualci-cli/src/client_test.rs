//! Tests of `client`.

use super::*;

/// Read one request from a test server's connection: its request line (`POST /api/v1/... HTTP/1.1`) and its body.
pub(crate) fn read_request(stream: &std::net::TcpStream) -> (String, Vec<u8>) {
    use std::io::{BufRead, BufReader, Read};
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let (mut request, mut length) = (String::new(), 0);
    reader.read_line(&mut request).unwrap();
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
    (request, body)
}

/// A server for one test: reads each request (its headers and body), then hands its stream to `answer` with the next
/// status in `statuses` (then 200). Returns its address and the count of requests so far.
pub(super) fn counting_server(
    statuses: Vec<u16>,
    answer: impl Fn(std::net::TcpStream, u16) + Send + 'static,
) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            read_request(&stream);
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            answer(stream, statuses.get(n).copied().unwrap_or(200));
        }
    });
    (url, seen)
}

/// An API server for one test: answers each request with the next status in `statuses`, then 200 with `{}`. A 0
/// closes the connection without answering; errors come with a `cf-ray`.
fn flaky_api(statuses: Vec<u16>) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::Write;
    counting_server(statuses, |mut stream, status| {
        if status == 0 {
            return;
        }
        let (body, ray) =
            if status == 200 { ("{}", "") } else { ("no healthy upstream", "cf-ray: 8f0c1a2b3c4d5e6f-ATL\r\n") };
        write!(
            stream,
            "HTTP/1.1 {status} X\r\nretry-after: 0\r\n{ray}content-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    })
}

/// A server for the download tests: the POST answers a download still building, each GET of it the next state in
/// `states` (ready ones with a URL to `/archive` here), and `/archive` a tar.zst of `files`.
fn download_server(states: Vec<&'static str>, files: Vec<(&'static str, &'static [u8])>) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let base = url.clone();
    let mut writer = visualci_core::bundle::Writer::new(Vec::new()).unwrap();
    for (path, bytes) in files {
        writer.add(path, bytes).unwrap();
    }
    let archive = writer.finish().unwrap();
    std::thread::spawn(move || {
        let mut gets = 0;
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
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
            let answer = if request.starts_with("GET /archive") {
                archive.clone()
            } else {
                let state = if request.starts_with("POST") {
                    assert!(request.contains("/api/v1/builds/7/downloads"), "{request}");
                    let filter: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(filter, json!({"state": "changed", "glob": "a/**"}));
                    "building"
                } else {
                    assert!(request.contains("/api/v1/downloads/d1"), "{request}");
                    gets += 1;
                    states[gets - 1]
                };
                let ready = state == "ready";
                serde_json::to_vec(&json!({
                    "id": "d1", "state": state, "error": (state == "failed").then_some("too big: narrow the glob"),
                    "url": ready.then(|| format!("{base}/archive")), "files": 2, "bytes": archive.len(),
                    "summary": {"build": 7, "snapshots": 1, "by_state": {"changed": 1}},
                }))
                .unwrap()
            };
            write!(stream, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", answer.len()).unwrap();
            stream.write_all(&answer).unwrap();
        }
    });
    url
}

#[test]
fn a_download_is_waited_for_and_unpacked_into_the_directory() {
    let url = download_server(vec!["building", "ready"], vec![("a/b/head.png", b"png"), ("manifest.json", b"{}")]);
    let client = api_client(&url);
    let filter = json!({"state": "changed", "glob": "a/**"});
    let download = client.download("7", &filter, std::time::Duration::from_secs(30)).unwrap();
    assert_eq!(download["state"], "ready");
    let dir = std::env::temp_dir().join(format!("visualci-download-{}", std::process::id()));
    let mut written = client.unpack_download(download["url"].as_str().unwrap(), &dir).unwrap();
    written.sort();
    assert_eq!(written, vec![PathBuf::from("a/b/head.png"), PathBuf::from("manifest.json")]);
    assert_eq!(std::fs::read(dir.join("a/b/head.png")).unwrap(), b"png");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_downloads_progress_reads_as_files_of_the_total() {
    let building = |progress| json!({"state": "building", "progress": progress});
    assert_eq!(super::download_progress(&building(json!(null))), None);
    assert_eq!(super::download_progress(&json!({"state": "pending"})), None);
    assert_eq!(
        super::download_progress(&building(json!({"files": 0, "total": null}))).as_deref(),
        Some("building the archive: counting the files")
    );
    assert_eq!(
        super::download_progress(&building(json!({"files": 120, "total": 600}))).as_deref(),
        Some("building the archive: 120 of 600 files")
    );
}

#[test]
fn a_download_that_failed_says_why() {
    let url = download_server(vec!["failed"], vec![]);
    let filter = json!({"state": "changed", "glob": "a/**"});
    let error = api_client(&url).download("7", &filter, std::time::Duration::from_secs(30)).unwrap_err();
    assert_eq!(error.to_string(), "too big: narrow the glob");
}

#[test]
fn api_calls_try_again_while_a_deploy_has_no_healthy_upstream() {
    let (url, seen) = flaky_api(vec![503, 502, 504, 429]);
    let answer = api_client(&url).post("/api/v1/builds/b1/snapshots", &json!({"snapshots": []})).unwrap();
    assert_eq!(answer, json!({}));
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 5);
}

#[test]
fn api_calls_try_again_through_cloudflares_origin_errors() {
    let (url, seen) = flaky_api(vec![522, 520, 521, 523, 524]);
    assert_eq!(api_client(&url).post("/api/v1/builds", &json!({})).unwrap(), json!({}));
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 6);
}

/// Cloudflare's TLS and tunnel errors (a 525 from inside Cloudflare failed an upload, 9 Dec 2026) and a connection
/// dropped without an answer are tried again too.
#[test]
fn api_calls_try_again_through_cloudflares_tls_errors_and_dropped_connections() {
    let (url, seen) = flaky_api(vec![525, 526, 0, 527, 530]);
    let answer = api_client(&url).post("/api/v1/builds/b1/snapshots", &json!({"snapshots": []})).unwrap();
    assert_eq!(answer, json!({}));
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 6);
}

/// The error names Cloudflare's ray, for a support case.
#[test]
fn an_api_error_names_cloudflares_ray() {
    let (url, _) = flaky_api(vec![525; 20]);
    let error = api_client(&url).get("/api/v1/builds/b1").unwrap_err().to_string();
    assert!(error.contains("525") && error.contains("cf-ray 8f0c1a2b3c4d5e6f-ATL"), "{error}");
}

#[test]
fn api_calls_give_up_after_ten_tries_and_never_retry_a_server_error() {
    let (url, seen) = flaky_api(vec![503; 20]);
    let error = api_client(&url).get("/api/v1/builds/b1").unwrap_err();
    assert!(error.to_string().contains("503"), "{error}");
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 10);

    let (url, seen) = flaky_api(vec![500, 500]);
    assert!(api_client(&url).get("/api/v1/builds/b1").is_err());
    assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 1);
}

pub(crate) fn api_client(url: &str) -> Client {
    Client { api_url: url.to_string(), token: "vci_test".into(), project: None, http: reqwest::blocking::Client::new() }
}

#[test]
fn finds_the_mcp_server_from_the_api_url() {
    assert_eq!(super::mcp_url_for("https://api.visualci.com"), "https://mcp.visualci.com/mcp");
    assert_eq!(super::mcp_url_for("https://api.visualci.com/"), "https://mcp.visualci.com/mcp");
    assert_eq!(super::mcp_url_for("http://127.0.0.1:5250"), "http://127.0.0.1:5250/mcp");
}
