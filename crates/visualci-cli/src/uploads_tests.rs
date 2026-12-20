use super::*;

fn options() -> SnapshotOptions {
    SnapshotOptions {
        prefix: String::new(),
        keep_extension: false,
        platform: String::new(),
        threshold: None,
        engine: None,
        format: None,
        from: None,
    }
}

#[test]
fn a_missing_path_names_the_folders_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let results = dir.path().join("test-results");
    for folder in ["traces", "screenshots", ".cache"] {
        std::fs::create_dir_all(results.join(folder)).unwrap();
    }
    std::fs::write(results.join("report.json"), "{}").unwrap();
    let missing = results.join("visual");
    let message = missing_path(&missing).to_string();
    assert_eq!(
        message,
        format!(
            "No snapshots: {} doesn't exist. Check that the tests ran and that they write there. {} has: \
             screenshots, traces.",
            missing.display(),
            results.display()
        )
    );

    // Five folders at most, then how many more
    for folder in ["a", "b", "c", "d"] {
        std::fs::create_dir(results.join(folder)).unwrap();
    }
    assert!(missing_path(&missing).to_string().ends_with(" has: a, b, c, d, screenshots and 1 more."));

    // No parent to look in: only what to check
    let nowhere = dir.path().join("nowhere/visual");
    assert_eq!(
        missing_path(&nowhere).to_string(),
        format!(
            "No snapshots: {} doesn't exist. Check that the tests ran and that they write there.",
            nowhere.display()
        )
    );
}

#[test]
fn every_upload_path_is_checked_before_any_is_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("home.png"), b"png").unwrap();
    let missing = dir.path().join("visual");
    for from in [None, Some("auto".to_string())] {
        let options = SnapshotOptions { from, ..options() };
        let err = snapshots_for(&[dir.path().join("home.png"), missing.clone()], &options).unwrap_err();
        assert!(err.is::<MissingPath>(), "{err:#}");
        assert!(err.to_string().starts_with(&format!("No snapshots: {} doesn't exist.", missing.display())));
    }
}

/// `visualci upload` closes the build with the same message the terminal shows, so the build page says what to
/// check.
#[test]
fn an_upload_of_a_missing_path_closes_the_build_with_its_message() {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = crate::client::tests::read_request(&stream);
        write!(stream, "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}").unwrap();
        sent.send(request).unwrap();
    });
    let client = crate::client::tests::api_client(&url);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("screenshots")).unwrap();
    let missing = dir.path().join("visual");

    let err = upload_snapshots(&client, Some("bld_1"), std::slice::from_ref(&missing), false, &options()).unwrap_err();
    let (request, body) = received.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    assert!(request.starts_with("POST /api/v1/builds/bld_1/abort "), "{request}");
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["message"], err.to_string());
    assert!(err.to_string().ends_with(&format!("{} has: screenshots.", dir.path().display())));
}
