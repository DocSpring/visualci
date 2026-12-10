//! Tests of `client::wait`.

use super::*;
use std::io::Write;
use std::time::Duration;

use crate::client::tests::api_client;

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
