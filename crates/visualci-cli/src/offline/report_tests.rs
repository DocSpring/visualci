use super::*;

#[test]
fn a_report_reviews_nothing() {
    let mut answer = json!({ "can_review": true, "build": { "can_review": true }, "rows": [{ "can_review": true }] });
    read_only(&mut answer);
    assert_eq!(
        answer,
        json!({ "can_review": false, "build": { "can_review": false }, "rows": [{ "can_review": false }] })
    );
}

#[test]
fn nothing_in_the_data_closes_its_script() {
    let name = "</script><script>alert(1)</script><!--<script";
    let answers = BTreeMap::from([("/api/x".to_string(), json!({ "name": name }))]);
    let html = page("<my-app>", &answers).unwrap();
    // The data's script ends only where the page ends it: once for the theme, once for the data, once for the screens
    assert_eq!(html.matches("</script>").count(), 3);
    assert!(!html.contains("<!--"), "a comment opened in a script changes where it ends");
    let data = html.split("type=\"application/json\">").nth(1).and_then(|d| d.split("</script>").next()).unwrap();
    assert!(!data.contains('<'));
    let back: BTreeMap<String, Value> = serde_json::from_str(data).unwrap();
    assert_eq!(back["/api/x"]["name"], name, "the same text, read back");
    assert!(html.contains("<title>VisualCI report: &lt;my-app&gt;</title>"));
}

#[test]
fn a_pdf_whose_first_page_is_unchanged_has_its_changed_page_as_thumbnail() {
    let e: manifest::Snapshot = serde_json::from_value(json!({
        "name": "refs/invoice", "kind": "pdf", "state": "changed", "mapping": 0, "reference": "refs/invoice.pdf",
        "pages": [
            { "page": 1, "state": "unchanged" },
            { "page": 2, "state": "changed", "reference_file": "files/0001/2-reference.png",
              "new_file": "files/0001/2-new.png", "diff_file": "files/0001/2-diff.png" },
        ],
    }))
    .unwrap();
    let m: Manifest = serde_json::from_value(json!({ "version": 1, "passed": false, "snapshots": [e] })).unwrap();
    let run = api::Run {
        project: "p".into(),
        branch: "b".into(),
        commit: String::new(),
        created_at: String::new(),
        user: "u".into(),
        config: None,
        references: "refs".into(),
        against: "refs".into(),
        dirty: false,
    };
    let build = api::build("t", &m, &run, &Reviews::new(), Vec::new());
    let thumbnail = build["snapshots"][0]["thumbnail_url"].as_str().unwrap_or_default();
    assert!(thumbnail.contains("/1/head"), "{thumbnail}");
}
