use serde_json::json;

use super::*;

#[test]
fn a_download_summary_counts_snapshots_by_state() {
    let download = json!({"bytes": 4_200_000, "summary": {"snapshots": 12, "by_state": {"added": 2, "changed": 10}}});
    assert_eq!(
        download_summary(&download, Path::new("visualci-build-7"), 37),
        "12 snapshots (2 added, 10 changed), 37 files, 4.2 MB compressed, into visualci-build-7/ (manifest.json \
         lists them)"
    );
}

#[test]
fn names_saved_images_by_their_label() {
    assert_eq!(
        image_file_name(2, "Page 2 (changed), diff, cropped to the changes:", "png"),
        "02-page-2-changed-diff-cropped-to-the-changes.png"
    );
    assert_eq!(image_file_name(1, "", "jpg"), "01.jpg");
    assert_eq!(image_file_name(3, &"x".repeat(200), "png"), "03.png");
}

#[test]
fn saves_a_results_images_in_order() {
    use base64::Engine as _;
    let dir = std::env::temp_dir().join(format!("visualci-cli-test-{}", std::process::id()));
    let png = base64::engine::general_purpose::STANDARD.encode(b"png bytes");
    let result = json!({ "content": [
        { "type": "text", "text": "{\"name\": \"receipt.pdf\"}" },
        { "type": "text", "text": "Page 1 (changed), base:" },
        { "type": "image", "data": png, "mimeType": "image/png" },
        { "type": "text", "text": "Page 1 (changed), head:" },
        { "type": "image", "data": png, "mimeType": "image/jpeg" },
    ] });
    let paths = save_tool_images(&result, &dir).unwrap();
    let names: Vec<_> = paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["01-page-1-changed-base.png", "02-page-1-changed-head.jpg"]);
    assert_eq!(std::fs::read(&paths[0]).unwrap(), b"png bytes");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn indents_json_text() {
    assert_eq!(readable(r#"{"a":1}"#), "{\n  \"a\": 1\n}");
    assert_eq!(readable("Page 1 (changed), base:"), "Page 1 (changed), base:");
}

#[test]
fn leaves_out_null_arguments() {
    assert_eq!(without_nulls(json!({ "build": "12", "only": null })), json!({ "build": "12" }));
}
