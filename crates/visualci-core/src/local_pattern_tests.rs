use super::*;

fn reference(new: &str, template: &str, path: &str) -> Option<String> {
    let pattern = Pattern::parse(new).unwrap();
    check_template(template, &pattern).unwrap();
    pattern.matches(path).map(|c| fill(template, &c).unwrap())
}

#[test]
fn the_designs_mappings_find_each_reference() {
    // .NET Verify: the received file beside the verified one
    assert_eq!(
        reference("**/{name}.received.{ext}", "{dir}/{name}.verified.{ext}", "Tests/Invoice.Renders.received.png"),
        Some("Tests/Invoice.Renders.verified.png".into())
    );
    // jest-image-snapshot: __received_output__ under __image_snapshots__
    assert_eq!(
        reference(
            "**/__image_snapshots__/__received_output__/{name}-received.png",
            "{dir}/../{name}-snap.png",
            "src/button/__image_snapshots__/__received_output__/button-test-js-primary-1-received.png"
        ),
        Some("src/button/__image_snapshots__/button-test-js-primary-1-snap.png".into())
    );
    // Two folders with the same relative paths
    assert_eq!(
        reference("tmp/screenshots/{path}", "spec/fixtures/screenshots/{path}", "tmp/screenshots/admin/users.png"),
        Some("spec/fixtures/screenshots/admin/users.png".into())
    );
    assert_eq!(
        reference("tmp/invoices/{path}.pdf", "spec/fixtures/{path}.pdf/page-1.png", "tmp/invoices/2026/a.pdf"),
        Some("spec/fixtures/2026/a.pdf/page-1.png".into())
    );
    assert_eq!(reference("tmp/screenshots/{path}", "x/{path}", "elsewhere/a.png"), None);
}

#[test]
fn wildcards_and_placeholders_match_as_documented() {
    let p = Pattern::parse("out/**/*.png").unwrap();
    assert!(p.matches("out/a.png").is_some() && p.matches("out/a/b/c.png").is_some());
    assert!(p.matches("out/a.jpg").is_none() && p.matches("other/a.png").is_none());
    let p = Pattern::parse("shots/{name}.{ext}").unwrap();
    let c = p.matches("shots/home.v2.png").unwrap();
    assert_eq!((c["name"].as_str(), c["ext"].as_str(), c["dir"].as_str()), ("home.v2", "png", "shots"));
    assert!(p.matches("shots/a/home.png").is_none(), "{{name}} is one name");
    let p = Pattern::parse("{path}.pdf/page-{page}.png").unwrap();
    let c = p.matches("docs/invoice.pdf/page-12.png").unwrap();
    assert_eq!((c["path"].as_str(), c["page"].as_str()), ("docs/invoice", "12"));
    assert!(p.matches("docs/invoice.pdf/page-0.png").is_none());
}

#[test]
fn where_to_look_is_the_fixed_folders() {
    assert_eq!(Pattern::parse("tmp/screenshots/{path}").unwrap().root(), "tmp/screenshots");
    assert_eq!(Pattern::parse("**/{name}.received.png").unwrap().root(), "");
    assert_eq!(Pattern::parse("cypress/snapshots/*/x.png").unwrap().root(), "cypress/snapshots");
    assert_eq!(Pattern::parse("out/home.png").unwrap().root(), "out");
    assert!(Pattern::parse("out/**/*.png").unwrap().has_wildcards());
}

#[test]
fn nothing_leaves_the_repository() {
    for bad in [
        "/etc/{name}",
        "../{path}",
        "a/../../{path}",
        "C:/x/{path}",
        "a\\{path}",
        "a/{nope}",
        "{path}/{path}",
        "a/{path",
    ] {
        assert!(Pattern::parse(bad).is_err(), "{bad}");
    }
    let c = Pattern::parse("out/{name}.png").unwrap().matches("out/a.png").unwrap();
    assert!(fill("{dir}/../../{name}.png", &c).unwrap_err().contains("leaves the repository"));
    assert!(fill("{dir}/{nope}.png", &c).unwrap_err().contains("isn't in the new file's pattern"));
    let p = Pattern::parse("out/{name}.png").unwrap();
    assert!(check_template("refs/{path}.png", &p).unwrap_err().contains("doesn't capture"));
    assert!(check_template("/refs/{name}.png", &p).is_err());
    assert_eq!(normalize("a/./b/../c"), Some("a/c".into()));
    assert_eq!(normalize(".."), None);
    assert_eq!(normalize("/a"), None);
}
