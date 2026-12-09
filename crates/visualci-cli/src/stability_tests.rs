use super::*;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("visualci-stability-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn snapshot(name: &str, path: PathBuf) -> Snapshot {
    Snapshot {
        name: name.into(),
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
    }
}

/// A 40 x 30 PNG, filled with `rgb`, written with the given compression.
fn png(rgb: [u8; 3], compression: image::codecs::png::CompressionType) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(40, 30, image::Rgb(rgb));
    let mut out = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        compression,
        image::codecs::png::FilterType::NoFilter,
    );
    img.write_with_encoder(encoder).unwrap();
    out
}

fn file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn captured_snapshots_come_back_as_they_were_sent_the_last_of_a_name_kept() {
    let dir = folder("capture");
    let run = dir.join("run-1");
    let a = file(&dir, "a.txt", b"one\n");
    let mut framework = snapshot("suite/b", dir.join("suite.snap"));
    framework.content = Some(b"exports[`b`] = 2;".to_vec());
    let mut failed = snapshot("c", PathBuf::new());
    failed.error = Some("AttributeError: boom".into());
    capture(&run, &[snapshot("a", a.clone()), framework, failed]).unwrap();
    std::fs::write(&a, b"two\n").unwrap();
    capture(&run, &[snapshot("a", a)]).unwrap();
    let back = captured(&run).unwrap();
    let names: Vec<&str> = back.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["suite/b", "c", "a"]);
    assert_eq!(std::fs::read(&back[2].path).unwrap(), b"two\n", "the copy, not the file the tests rewrite");
    assert_eq!(back[0].content.as_deref(), Some(&b"exports[`b`] = 2;"[..]));
    assert_eq!(back[1].error.as_deref(), Some("AttributeError: boom"));
    assert!(captured(&dir.join("nothing")).unwrap().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn runs_are_compared_by_what_the_server_compares() {
    use image::codecs::png::CompressionType::{Best, Fast};
    let dir = folder("compare");
    let shot =
        |run: &str, rgb, compression| snapshot("home.png", file(&dir, &format!("{run}.png"), &png(rgb, compression)));
    // The same pixels written differently are one version: VisualCI compares pixels
    let same = vec![vec![shot("1", [10, 20, 30], Fast)], vec![shot("2", [10, 20, 30], Best)]];
    assert!(std::fs::read(&same[0][0].path).unwrap() != std::fs::read(&same[1][0].path).unwrap());
    assert!(unstable(&same).unwrap().is_empty());
    let other = vec![vec![shot("3", [10, 20, 30], Fast)], vec![shot("4", [10, 20, 31], Fast)]];
    assert_eq!(unstable(&other).unwrap(), [("home.png".to_string(), String::new())]);

    // Text after its own ignore rules: a timestamp the rule leaves out doesn't count
    let json = |run: &str, at: &str| {
        let mut s =
            snapshot("api", file(&dir, &format!("{run}.json"), format!(r#"{{"id":1,"at":"{at}"}}"#).as_bytes()));
        s.ignore = Some(serde_json::json!({ "json_paths": ["$.at"] }));
        s
    };
    assert!(unstable(&[vec![json("5", "10:00")], vec![json("6", "10:01")]]).unwrap().is_empty());
    let mut bare = json("7", "10:02");
    bare.ignore = None;
    let mut bare2 = json("8", "10:03");
    bare2.ignore = None;
    assert_eq!(unstable(&[vec![bare], vec![bare2]]).unwrap().len(), 1);

    // Made by only some runs; failed in every run (whatever the message says) is the same
    let only = vec![vec![shot("9", [1, 2, 3], Fast)], vec![]];
    assert_eq!(unstable(&only).unwrap().len(), 1);
    let fail = |m: &str| Snapshot { error: Some(m.into()), ..snapshot("crash", PathBuf::new()) };
    assert!(unstable(&[vec![fail("at 10:00")], vec![fail("at 10:01")]]).unwrap().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_pdf_goes_by_what_it_draws() {
    let dir = folder("pdf");
    let bytes = include_bytes!("../../visualci-renderer/tests/fixtures/form_field_kids.pdf");
    let key = content_key(&snapshot("form", file(&dir, "form.pdf", bytes))).unwrap();
    assert_eq!(key, format!("pdf:{}", visualci_core::pdf::fingerprint_bytes(bytes).document));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn each_run_starts_from_an_empty_output_folder_and_the_last_is_kept() {
    let dir = folder("runs");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("stale.txt"), b"from yesterday").unwrap();
    let count = std::cell::Cell::new(0);
    let run = |capture: &Path| {
        count.set(count.get() + 1);
        assert!(std::fs::read_dir(&out).unwrap().next().is_none(), "run {} found files", count.get());
        // One file the same every run, one that differs, and one sent through the CLI (captured)
        std::fs::write(out.join("same.txt"), b"same").unwrap();
        std::fs::write(out.join("clock.txt"), format!("run {}", count.get())).unwrap();
        crate::stability::capture(capture, &[snapshot("sent", file(&dir, "sent.txt", b"sent"))])?;
        Ok(if count.get() == 2 { 1 } else { 0 })
    };
    let uploads = || -> Result<Vec<Snapshot>> {
        let mut files: Vec<Snapshot> = std::fs::read_dir(&out)?
            .map(|e| {
                let path = e.unwrap().path();
                let name = path.file_stem().unwrap().to_str().unwrap().to_string();
                snapshot(&name, path)
            })
            .collect();
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(files)
    };
    let done = run_all(3, run, Some(&uploads)).unwrap();
    assert_eq!(count.get(), 3);
    assert_eq!(done.status, 1, "the first run that failed");
    assert_eq!(done.unstable, [("clock".to_string(), String::new())]);
    let mut names: Vec<&str> = done.last.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["clock", "same", "sent"]);
    assert!(out.join("clock.txt").exists(), "the last run's files are left where the tests wrote them");
    assert!(done.dir.join("before/files").exists(), "the stale file was moved aside, not deleted");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&done.dir).unwrap();
}

#[test]
fn uploaded_images_go_by_pixels_from_a_folder_the_tests_make() {
    use image::codecs::png::CompressionType::{Best, Fast};
    let dir = folder("images");
    let out = dir.join("shots");
    let count = std::cell::Cell::new(0);
    let run = |capture: &Path| {
        count.set(count.get() + 1);
        std::fs::create_dir_all(&out)?;
        // The same pixels, written differently every run; sent through the CLI and listed in uploads both
        let bytes = png([200, 10, 10], if count.get() % 2 == 1 { Fast } else { Best });
        std::fs::write(out.join("home.png"), &bytes)?;
        crate::stability::capture(capture, &[snapshot("home", out.join("home.png"))])?;
        Ok(0)
    };
    let uploads = || -> Result<Vec<Snapshot>> {
        // Like client::collect: a folder that isn't there yet is listed as itself
        if !out.exists() {
            return Ok(vec![snapshot("shots", out.clone())]);
        }
        Ok(vec![snapshot("home", out.join("home.png"))])
    };
    let done = run_all(3, run, Some(&uploads)).unwrap();
    assert!(done.unstable.is_empty(), "{:?}", done.unstable);
    assert_eq!(done.last.len(), 1, "sent once, though both the CLI and uploads had it");
    let first = captured(&done.dir.join("run-1")).unwrap();
    assert_eq!(client::classify(&first[0].path, &std::fs::read(&first[0].path).unwrap()).unwrap().0, "image");
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::remove_dir_all(&done.dir).unwrap();
}

#[test]
fn a_run_ended_by_a_signal_stops_the_rest() {
    let count = std::cell::Cell::new(0);
    let run = |_: &Path| {
        count.set(count.get() + 1);
        Ok(130)
    };
    let err = run_all(3, run, None).err().unwrap();
    assert_eq!(count.get(), 1);
    assert!(err.to_string().contains("was stopped (exit 130)"), "{err}");
}

#[test]
fn only_the_snapshots_the_runs_found_unstable_are_sent_marked() {
    let unstable = std::collections::HashSet::from([("web/a".to_string(), String::new())]);
    let snapshots = [snapshot("web/a", PathBuf::new()), snapshot("web/b", PathBuf::new())];
    let mut params = vec![serde_json::json!({ "name": "web/a" }), serde_json::json!({ "name": "web/b" })];
    mark(&unstable, &mut params, &snapshots);
    assert_eq!(params[0]["unstable"], true);
    assert!(params[1].get("unstable").is_none());
}
