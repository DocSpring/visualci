//! Tests of `config`.
use super::*;
use serde_json::json;

#[test]
fn a_gallery_publishes_ci_unless_it_names_another_environment() {
    let config =
        Config::from_json(&json!({ "gallery": { "groups": [{ "name": "Web", "include": ["web/**"] }] } })).unwrap();
    assert_eq!(config.gallery.unwrap().environment(), "ci");
    let config = Config::from_json(&json!({ "gallery": {
        "environment": "laptop", "groups": [{ "name": "Web", "include": ["web/**"] }],
    } }))
    .unwrap();
    assert_eq!(config.gallery.unwrap().environment(), "laptop");
    for bad in ["", "Laptop", "-x", "my laptop", &"a".repeat(41)] {
        let e = Config::from_json(&json!({ "gallery": {
            "environment": bad, "groups": [{ "name": "Web", "include": ["web/**"] }],
        } }))
        .unwrap_err();
        assert!(e.to_string().contains("gallery.environment"), "{bad}: {e}");
    }
}

#[test]
fn gallery_groups_match_by_glob_and_are_checked() {
    let config = Config::from_json(&json!({ "gallery": { "groups": [
        { "name": "iOS", "include": ["ios/**"] },
        { "name": "Web", "title": "In the browser", "include": ["screenshots/**/1440-*"] },
    ] } }))
    .unwrap();
    let gallery = config.gallery.unwrap();
    assert_eq!(gallery.group_of("ios/home/dark").map(|g| g.name.as_str()), Some("iOS"));
    assert_eq!(gallery.group_of("screenshots/app/1440-light").map(|g| g.name.as_str()), Some("Web"));
    assert_eq!(gallery.group_of("screenshots/app/390-light"), None);
    for (bad, why) in [
        (json!({ "groups": [] }), "at least one group"),
        (json!({ "groups": [{ "name": "", "include": ["a"] }] }), "name is required"),
        (json!({ "groups": [{ "name": "A", "include": [] }] }), "1 to 50"),
        (json!({ "groups": [{ "name": "A", "include": ["a"] }, { "name": "a", "include": ["b"] }] }), "already called"),
        (json!({ "groups": [{ "name": "A", "include": ["a{"] }] }), "glob"),
    ] {
        let e = Config::from_json(&json!({ "gallery": bad })).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
    }
}

fn rule(glob: &str, path: &str) -> ScopedIgnoreRule {
    ScopedIgnoreRule { snapshots: glob.into(), json_paths: vec![path.into()], ..Default::default() }
}

#[test]
fn parses_the_documented_example() {
    let c = Config::from_json(&json!({
        "project": "docspring/pdf-acceptance",
        "ignore": [
            {"snapshots": "api/invoices/**", "json_paths": ["$.generated_at", "$.items[*].id"]},
            {"snapshots": "emails/*.html", "text_patterns": ["Sent \\d{4}-\\d{2}-\\d{2}"]}
        ],
        "threshold": {"screenshots/**": 0.1, "pdfs/**": 0},
        "pdf": {"engine": "pdfbox", "dpi": 140},
        "ci_mode": "review",
        "uploads": [{"path": "spec/artifacts"}, {"from": "auto", "path": "src"}, {"path": "./a/../b"}]
    }))
    .unwrap();
    assert_eq!(c.ci_mode, Some(CiMode::Review));
    assert_eq!(c.pdf.unwrap().engine, Some(PdfEngine::Pdfbox));
    assert_eq!(c.uploads.len(), 3);
}

#[test]
fn every_ignore_rule_needs_a_scope() {
    let e = Config::from_json(&json!({"ignore": [{"json_paths": ["$.a"]}]})).unwrap_err();
    assert!(e.contains("snapshots"), "{e}");
    let e = Config::from_json(&json!({"ignore": [{"snapshots": " ", "json_paths": ["$.a"]}]})).unwrap_err();
    assert!(e.contains("names the snapshots"), "{e}");
    let e = Config::from_json(&json!({"ignore": [{"snapshots": "a/**"}]})).unwrap_err();
    assert!(e.contains("ignores nothing"), "{e}");
}

#[test]
fn rejects_bad_values() {
    for (value, needle) in [
        (json!({"threshold": 2}), "threshold"),
        (json!({"threshold": {"a/[": 0.1}}), "glob"),
        (json!({"pdf": {"dpi": 10}}), "dpi"),
        (json!({"pdf": {"engine": "chrome"}}), "unknown variant"),
        (json!({"ci_mode": "maybe"}), "unknown variant"),
        (json!({"ignore": [{"snapshots": "a/**", "json_paths": ["$.a["]}]}), "JSON path"),
        (json!({"uploads": [{"path": "x", "from": "nope"}]}), "framework"),
        (json!({"thresold": 0.1}), "unknown field"),
        (json!({"project": "just-one"}), "organization/project"),
        (json!({"uploads": [{"path": "/etc"}]}), "inside the repository"),
        (json!({"uploads": [{"path": "a/../../b"}]}), "inside the repository"),
        (json!({"ignore": [{"snapshots": "a/**", "text_patterns": [""]}]}), "can't be empty"),
        (json!({"ignore": [{"snapshots": "a/**", "json_paths": ["$.a"], "paths": ["$.b"]}]}), "unknown field"),
    ] {
        let e = Config::from_json(&value).unwrap_err();
        assert!(e.contains(needle), "{value}: {e}");
    }
}

#[test]
fn rules_apply_by_glob() {
    let rules = vec![rule("api/invoices/**", "$.a"), rule("api/*/log.json", "$.b"), rule("emails/*.html", "$.c")];
    assert_eq!(rules_for(&rules, "api/invoices/2026/one").json_paths, vec!["$.a"]);
    assert_eq!(rules_for(&rules, "api/users/log.json").json_paths, vec!["$.b"]);
    // `*` doesn't cross a slash.
    assert!(rules_for(&rules, "emails/en/welcome.html").is_empty());
    assert!(rules_for(&rules, "other").is_empty());
    let c = Config { ignore: Some(rules), ..Default::default() };
    assert_eq!(c.ignore_rules_for("emails/welcome.html").unwrap().json_paths, vec!["$.c"]);
    assert_eq!(Config::default().ignore_rules_for("x"), None);
}

#[test]
fn image_masks_parse_and_apply_by_glob() {
    let c = Config::from_json(&json!({"ignore": [
        {"snapshots": "ios/**", "region": {"bottom": 150}},
        {"snapshots": "screenshots/app/**", "rects": [{"x": 0, "y": 0, "width": 300, "height": 40}]},
        {"snapshots": "api/**", "json_paths": ["$.id"]},
    ]}))
    .unwrap();
    let rules = c.ignore.unwrap();
    let ios = mask_for(&rules, "ios/usage-dark");
    assert_eq!(ios.edges, vec![Edges { bottom: Some(150), ..Default::default() }]);
    assert!(ios.rects.is_empty());
    assert_eq!(mask_for(&rules, "screenshots/app/home").rects, vec![Rect { x: 0, y: 0, width: 300, height: 40 }]);
    assert!(mask_for(&rules, "android/usage-dark").is_empty());
    assert!(mask_for(&rules, "api/x").is_empty());
    assert_eq!(mask_for(&rules, "android/x").key(), None);
    assert!(ios.key().is_some_and(|k| k.len() == 16));
    // A rule's text parts don't apply to images, nor its mask to text.
    assert!(rules_for(&rules, "ios/usage-dark").is_empty());
}

#[test]
fn image_masks_resolve_against_the_canvas() {
    use crate::diff::Region;
    let mask = ImageMask {
        edges: vec![Edges { bottom: Some(150), right: Some(500), ..Default::default() }],
        rects: vec![Rect { x: 90, y: 90, width: 50, height: 50 }, Rect { x: 200, y: 0, width: 5, height: 5 }],
        ..Default::default()
    };
    assert_eq!(
        mask.resolve(100, 400),
        vec![
            Region { x: 0, y: 250, width: 100, height: 150 },
            Region { x: 0, y: 0, width: 100, height: 400 },
            Region { x: 90, y: 90, width: 10, height: 50 },
        ]
    );
}

#[test]
fn rejects_bad_masks() {
    for (rule, needle) in [
        (json!({"snapshots": "a/**", "region": {}}), "names no edge"),
        (json!({"snapshots": "a/**", "region": {"bottom": 0}}), "1 to 100000"),
        (json!({"snapshots": "a/**", "region": {"middle": 4}}), "unknown field"),
        // "invalid value", or "invalid number" with serde_json's arbitrary_precision,
        // which the app's dependencies turn on.
        (json!({"snapshots": "a/**", "region": {"bottom": -4}}), "invalid"),
        (json!({"snapshots": "a/**", "rects": [{"x": 0, "y": 0, "width": 0, "height": 4}]}), "rects[0]"),
        (json!({"snapshots": "a/**", "rects": [{"x": 0, "y": 0, "width": 4}]}), "missing field `height`"),
        (json!({"region": {"bottom": 4}}), "snapshots"),
    ] {
        let e = Config::from_json(&json!({ "ignore": [rule] })).unwrap_err();
        assert!(e.contains(needle), "{needle}: {e}");
    }
    let many: Vec<_> = (0..101).map(|i| json!({"snapshots": format!("a{i}"), "region": {"top": 1}})).collect();
    let e = Config::from_json(&json!({ "ignore": many })).unwrap_err();
    assert!(e.contains("at most 100 regions"), "{e}");
}

#[test]
fn the_longest_matching_threshold_glob_wins() {
    let c = Config::from_json(&json!({"threshold": {"**": 0.05, "screenshots/**": 0.1, "screenshots/maps/**": 0.3}}))
        .unwrap();
    assert_eq!(c.threshold_for("screenshots/maps/nz"), Some(0.3));
    assert_eq!(c.threshold_for("screenshots/home"), Some(0.1));
    assert_eq!(c.threshold_for("pdfs/a"), Some(0.05));
    let c = Config::from_json(&json!({"threshold": {"screenshots/**": 0.1}})).unwrap();
    assert_eq!(c.threshold_for("pdfs/a"), None);
    let c = Config::from_json(&json!({"threshold": 0})).unwrap();
    assert_eq!(c.threshold_for("anything"), Some(0.0));
}

#[test]
fn schema_lists_the_fields() {
    let schema = Config::json_schema().to_string();
    for field in ["ignore", "threshold", "pdf", "ci_mode", "uploads", "snapshots"] {
        assert!(schema.contains(field), "{field}");
    }
}
