//! Tests of `client`.
/// A file in a folder is named with `/` between its parts on every OS, and so is a prefix written with `\` (CI's
/// action-os job runs this on Windows and macOS).
#[test]
fn a_file_in_a_folder_is_named_with_slashes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("charts/dark")).unwrap();
    std::fs::write(dir.path().join("charts/dark/bar.png"), b"\x89PNG").unwrap();
    let (found, _) = super::collect(&[dir.path().to_path_buf()], "app/", false).unwrap();
    let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["app/charts/dark/bar"]);
    // A prefix written with backslashes, as on Windows, too
    let (found, _) = super::collect(&[dir.path().to_path_buf()], "crate\\snapshots\\", false).unwrap();
    let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["crate/snapshots/charts/dark/bar"]);
}

/// A prefix is the folder its names go in, so `prefix: screenshots` with a `screenshots/**` threshold matches (10 Dec
/// 2026, stranger run 6: it named `home.png` `screenshotshome`); one that ends in a separator is kept as written.
#[test]
fn a_prefix_is_a_folder_unless_it_ends_in_a_separator() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("home.png"), b"\x89PNG").unwrap();
    for (prefix, name) in [
        ("screenshots", "screenshots/home"),
        ("screenshots/", "screenshots/home"),
        ("app\\shots", "app/shots/home"),
        ("v2-", "v2-home"),
        ("v2_", "v2_home"),
        ("v2.", "v2.home"),
        ("", "home"),
    ] {
        let (found, _) = super::collect(&[dir.path().to_path_buf()], prefix, false).unwrap();
        let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, [name], "prefix {prefix:?}");
    }
    // Twice is the same as once: visualci.yml's upload prefix goes after the command line's
    assert_eq!(super::folder_prefix(&super::folder_prefix("shots")), "shots/");
}

/// A storage server for one test: answers each PUT with the next status in `statuses` (then 200), and counts
/// them.
fn store(statuses: Vec<u16>) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/blob", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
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
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let status = statuses.get(n).copied().unwrap_or(200);
            write!(stream, "HTTP/1.1 {status} X\r\nretry-after: 0\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .unwrap();
        }
    });
    (url, seen)
}

/// An API server for one test: answers each request with the next status in `statuses`, then 200 with `{}`. A 0
/// closes the connection without answering; errors come with a `cf-ray`.
fn flaky_api(statuses: Vec<u16>) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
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
            let n = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let status = statuses.get(n).copied().unwrap_or(200);
            if status == 0 {
                drop(stream);
                continue;
            }
            let (body, ray) =
                if status == 200 { ("{}", "") } else { ("no healthy upstream", "cf-ray: 8f0c1a2b3c4d5e6f-ATL\r\n") };
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nretry-after: 0\r\n{ray}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (url, seen)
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

fn client() -> Client {
    Client { api_url: String::new(), token: String::new(), project: None, http: reqwest::blocking::Client::new() }
}

/// A VisualCI server for one test: `/api/v1/live/builds/b1` answers what `live` writes (after the status line),
/// `/api/v1/builds/b1` the build as `polled` says. Counts the requests to each.
fn api(
    live: fn(&mut std::net::TcpStream),
    polled: Option<bool>,
) -> (String, std::sync::Arc<[std::sync::atomic::AtomicUsize; 2]>) {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let counts = std::sync::Arc::new([std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0)]);
    let seen = counts.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let seen = seen.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                }
                if first.contains("/api/v1/live/builds/b1") {
                    seen[0].fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    live(&mut stream);
                } else {
                    seen[1].fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let body = build_json(polled);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                }
            });
        }
    });
    (url, counts)
}

use std::io::Write;

fn build_json(passed: Option<bool>) -> String {
    let state = if passed.is_some() { "completed" } else { "processing" };
    json!({
        "id": "b1", "number": 1, "project": "acme/web", "state": state, "review_state": "unreviewed",
        "conclusion": null, "ci_mode": "wait", "passed": passed, "stats": {}, "error": null,
        "url": "https://app.visualci.test/acme/web/builds/1",
    })
    .to_string()
}

fn event_stream_head(stream: &mut std::net::TcpStream) {
    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\n\r\n");
    let _ = stream.flush();
}

fn api_client(url: &str) -> Client {
    Client { api_url: url.to_string(), token: "vci_test".into(), project: None, http: reqwest::blocking::Client::new() }
}

fn quick() -> WaitTiming {
    WaitTiming {
        first_event: Duration::from_millis(300),
        silence: Duration::from_secs(2),
        reconnect: Duration::from_millis(10),
        backstop: Duration::from_secs(60),
        poll_every: Duration::from_millis(50),
        until_processed: false,
    }
}

use std::time::Duration;

#[test]
fn wait_follows_the_live_stream_until_the_build_is_decided() {
    let (url, counts) = api(
        |s| {
            event_stream_head(s);
            let _ = write!(s, ": keep-alive\n\nevent: snapshot\ndata: {}\n\n", build_json(None));
            let _ = s.flush();
            std::thread::sleep(Duration::from_millis(100));
            let _ = write!(s, "event: build\ndata: {}\n\n", build_json(Some(false)));
            let _ = s.flush();
            std::thread::sleep(Duration::from_secs(5));
        },
        None,
    );
    let build = api_client(&url).wait_with("b1", Duration::from_secs(10), quick()).unwrap();
    assert_eq!(build.passed, Some(false), "exit code 1 follows from it");
    assert_eq!(counts[1].load(std::sync::atomic::Ordering::SeqCst), 0, "no polling");
}

#[test]
fn a_wait_that_starts_after_the_build_finished_returns_at_once() {
    let (url, counts) = api(
        |s| {
            event_stream_head(s);
            let _ = write!(s, "event: snapshot\ndata: {}\n\n", build_json(Some(true)));
            let _ = s.flush();
            std::thread::sleep(Duration::from_secs(5));
        },
        None,
    );
    let start = std::time::Instant::now();
    let build = api_client(&url).wait_with("b1", Duration::from_secs(10), WaitTiming::default()).unwrap();
    assert_eq!(build.passed, Some(true));
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    assert_eq!(counts[1].load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn wait_polls_when_the_server_has_no_live_stream() {
    let (url, counts) = api(
        |s| {
            let _ = write!(s, "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        },
        Some(true),
    );
    let build = api_client(&url).wait_with("b1", Duration::from_secs(10), quick()).unwrap();
    assert_eq!(build.passed, Some(true));
    assert_eq!(counts[0].load(std::sync::atomic::Ordering::SeqCst), 1, "one try at the stream");
    assert_eq!(counts[1].load(std::sync::atomic::Ordering::SeqCst), 1, "then a read");
}

#[test]
fn wait_polls_when_a_proxy_holds_the_stream_back() {
    let (url, counts) = api(
        |s| {
            event_stream_head(s);
            // A buffering proxy: the events never arrive
            std::thread::sleep(Duration::from_secs(5));
        },
        Some(true),
    );
    let start = std::time::Instant::now();
    let build = api_client(&url).wait_with("b1", Duration::from_secs(10), quick()).unwrap();
    assert_eq!(build.passed, Some(true));
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    assert_eq!(counts[1].load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn wait_reads_the_build_when_the_stream_only_keeps_alive() {
    let (url, counts) = api(
        |s| {
            event_stream_head(s);
            let _ = write!(s, "event: snapshot\ndata: {}\n\n", build_json(None));
            let _ = s.flush();
            // The server's listener stopped hearing: comments, never the change
            for _ in 0..50 {
                std::thread::sleep(Duration::from_millis(100));
                let _ = write!(s, ": keep-alive\n\n");
                let _ = s.flush();
            }
        },
        Some(true),
    );
    let timing = WaitTiming { backstop: Duration::from_millis(300), ..quick() };
    let start = std::time::Instant::now();
    let build = api_client(&url).wait_with("b1", Duration::from_secs(10), timing).unwrap();
    assert_eq!(build.passed, Some(true));
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    assert_eq!(counts[0].load(std::sync::atomic::Ordering::SeqCst), 1, "still the first stream");
}

#[test]
fn wait_processed_stops_at_a_completed_build_still_waiting_for_review() {
    let (url, _) = api(
        |s| {
            event_stream_head(s);
            let pending = json!({
                "id": "b1", "number": 1, "project": "acme/web", "state": "completed", "review_state": "pending",
                "conclusion": "changes", "ci_mode": "wait", "passed": null, "stats": {}, "error": null,
                "url": "https://app.visualci.test/acme/web/builds/1",
            });
            let _ = write!(s, "event: build\ndata: {pending}\n\n");
            let _ = s.flush();
            std::thread::sleep(Duration::from_secs(5));
        },
        None,
    );
    let start = std::time::Instant::now();
    let timing = WaitTiming { until_processed: true, ..quick() };
    let build = api_client(&url).wait_with("b1", Duration::from_secs(10), timing).unwrap();
    assert_eq!((build.state.as_str(), build.passed), ("completed", None));
    assert!(start.elapsed() < Duration::from_secs(3), "not the whole timeout: {:?}", start.elapsed());
}

#[test]
fn wait_answers_the_undecided_build_at_its_timeout() {
    let (url, counts) = api(
        |s| {
            event_stream_head(s);
            let _ = write!(s, "event: snapshot\ndata: {}\n\n", build_json(None));
            let _ = s.flush();
            std::thread::sleep(Duration::from_secs(5));
        },
        None,
    );
    let build = api_client(&url).wait_with("b1", Duration::from_millis(500), quick()).unwrap();
    assert_eq!(build.passed, None, "exit code 3 follows from it");
    assert_eq!(counts[1].load(std::sync::atomic::Ordering::SeqCst), 1, "a last read at the deadline");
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

#[test]
fn finds_the_mcp_server_from_the_api_url() {
    assert_eq!(super::mcp_url_for("https://api.visualci.com"), "https://mcp.visualci.com/mcp");
    assert_eq!(super::mcp_url_for("https://api.visualci.com/"), "https://mcp.visualci.com/mcp");
    assert_eq!(super::mcp_url_for("http://127.0.0.1:5250"), "http://127.0.0.1:5250/mcp");
}

use super::*;

#[test]
fn files_that_differ_only_by_extension_clash_unless_extensions_are_kept() {
    let dir = std::env::temp_dir().join(format!("visualci-clash-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("emails")).unwrap();
    std::fs::write(dir.join("emails/welcome.html"), "<p>Hi</p>").unwrap();
    std::fs::write(dir.join("emails/welcome.txt"), "Hi").unwrap();
    let snaps = |keep: bool| -> Vec<Snapshot> {
        collect(std::slice::from_ref(&dir), "e/", keep)
            .unwrap()
            .0
            .into_iter()
            .map(|(name, path)| Snapshot {
                name,
                platform: String::new(),
                path,
                threshold: None,
                engine: None,
                format: None,
                content: None,
                ignore: None,
                meta: None,
                error: None,
                kind: None,
            })
            .collect()
    };
    let err = check_unique(&snaps(false)).unwrap_err().to_string();
    assert!(err.contains("e/emails/welcome:") && err.contains("welcome.html") && err.contains("welcome.txt"), "{err}");
    assert!(err.contains("--keep-extension"), "{err}");
    let kept = snaps(true);
    check_unique(&kept).unwrap();
    let mut names: Vec<&str> = kept.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["e/emails/welcome.html", "e/emails/welcome.txt"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sends_text_of_any_kind_and_skips_binaries_with_a_reason() {
    let dir = std::env::temp_dir().join(format!("visualci-collect-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("docs/guide.md"), "# Guide\n").unwrap();
    std::fs::write(dir.join("config.yaml"), "a: 1\n").unwrap();
    std::fs::write(dir.join("icon.svg"), "<svg/>").unwrap();
    std::fs::write(dir.join("data.bin"), [0u8, 159, 146, 150]).unwrap();
    std::fs::write(dir.join(".DS_Store"), "x").unwrap();
    std::fs::write(dir.join("utf8.txt"), "caf\u{e9} ✓").unwrap();
    let (sent, skipped) = collect(std::slice::from_ref(&dir), "", false).unwrap();
    let names: Vec<&str> = sent.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["config", "docs/guide", "icon", "utf8"]);
    let reasons: Vec<(String, &str)> =
        skipped.iter().map(|(p, r)| (p.file_name().unwrap().to_string_lossy().into_owned(), r.as_str())).collect();
    assert_eq!(reasons.len(), 2);
    assert!(reasons.iter().any(|(n, r)| n == ".DS_Store" && *r == "hidden file"));
    assert!(reasons.iter().any(|(n, r)| n == "data.bin" && r.starts_with("binary")));
    std::fs::remove_dir_all(&dir).unwrap();
    // A multi-byte character cut off at the end of the sample is still text.
    assert!(!looks_binary(&"✓".as_bytes()[..2]));
}
