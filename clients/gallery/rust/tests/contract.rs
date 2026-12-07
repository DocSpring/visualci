//! The gallery contract's golden fixtures (../contract): every fixture's manifest and options give exactly its
//! model.json and gallery.html, and every manifest in errors/ and option in option-errors/ is refused with the
//! message in its .message file.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use visualci_gallery::{
    Error, Gallery, Options, ScreenshotOptions, build_model, manifest_url, options_json, render, screenshot,
    screenshot_markdown,
};

fn contract() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../contract")
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn listed(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| ext.is_empty() && p.is_dir() || p.extension().is_some_and(|x| x == ext))
        .collect();
    v.sort();
    assert!(!v.is_empty(), "nothing in {}", dir.display());
    v
}

#[test]
fn fixtures() {
    for dir in listed(&contract().join("fixtures"), "") {
        let manifest = read(&dir.join("manifest.json"));
        let options = Options::from_json(&read(&dir.join("options.json"))).unwrap();
        let model = build_model(&manifest, &options).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        assert_eq!(read(&dir.join("model.json")), serde_json::to_value(&model).unwrap(), "{}", dir.display());
        assert_eq!(
            fs::read_to_string(dir.join("gallery.html")).unwrap(),
            render(&manifest, &options).unwrap(),
            "{}",
            dir.display()
        );
    }
}

fn message(path: &Path) -> String {
    fs::read_to_string(path.with_extension("message")).unwrap()
}

#[test]
fn refuses_manifests() {
    for path in listed(&contract().join("errors"), "json") {
        match render(&read(&path), &Options::default()) {
            Err(Error::Invalid(m)) => assert_eq!(message(&path), format!("{m}\n"), "{}", path.display()),
            other => panic!("{}: {other:?}", path.display()),
        }
    }
}

#[test]
fn refuses_options() {
    let manifest = read(&contract().join("fixtures/visualci/manifest.json"));
    for path in listed(&contract().join("option-errors"), "json") {
        let options = Options::from_json(&read(&path)).unwrap();
        match render(&manifest, &options) {
            Err(Error::Invalid(m)) => assert_eq!(message(&path), format!("{m}\n"), "{}", path.display()),
            other => panic!("{}: {other:?}", path.display()),
        }
    }
}

#[test]
fn builder_matches_json_options() {
    let dir = contract().join("fixtures/fleetlayer");
    let manifest = read(&dir.join("manifest.json"));
    let from_json = Options::from_json(&read(&dir.join("options.json"))).unwrap();
    let built = Options::default()
        .title(None)
        .screen(
            "overview",
            Some("Overview"),
            Some("What needs you, every machine with its sessions, and the newest events."),
        )
        .screen("access", Some("Access"), Some("Requests waiting for your approval."))
        .screen("pages-edit-preview", Some("The preview"), None)
        .screen("ios/sessions", Some("Sessions"), Some("Every session on every machine."))
        .order(&["overview", "access", "ios/sessions", "ios/approval"])
        .group("Mac approver", None, Some("desktop"), Some("contain"));
    assert_eq!(render(&manifest, &from_json).unwrap(), render(&manifest, &built).unwrap());
}

#[test]
fn dimension_builder_matches_json_options() {
    let dir = contract().join("fixtures/dimensions");
    let manifest = read(&dir.join("manifest.json"));
    let from_json = Options::from_json(&read(&dir.join("options.json"))).unwrap();
    let built = Options::default()
        .dimension(
            "theme",
            None,
            None,
            &[
                ("light", Some("Light"), None),
                ("dark", Some("Dark"), None),
                ("high-contrast", Some("High contrast"), None),
            ],
        )
        .dimension(
            "size",
            None,
            None,
            &[
                ("desktop", Some("Desktop"), None),
                ("tablet", Some("Tablet"), Some(1024)),
                ("phone", Some("Phone"), Some(768)),
            ],
        )
        .dimension(
            "lang",
            Some("Language"),
            None,
            &[
                ("en", Some("English"), None),
                ("fr", Some("Français"), None),
                ("de", Some("Deutsch"), None),
                ("ja", Some("日本語"), None),
            ],
        )
        .order(&["pricing", "home"]);
    assert_eq!(render(&manifest, &from_json).unwrap(), render(&manifest, &built).unwrap());
    // A new dimension needs values; a group's size must be one of the size dimension's.
    let invalid = Options::default().dimension("lang", None, None, &[]);
    assert!(
        matches!(render(&manifest, &invalid), Err(Error::Invalid(m)) if m == "gallery option dimensions is invalid")
    );
    let invalid = Options::default().group("Web", None, Some("tablet"), None);
    assert!(matches!(render(&manifest, &invalid), Err(Error::Invalid(m)) if m == "gallery option groups is invalid"));
}

#[test]
fn preload_builder_matches_json_options() {
    let manifest = read(&contract().join("fixtures/thumbs/manifest.json"));
    let from_json = Options::from_json(&read(&contract().join("fixtures/thumbs/options.json"))).unwrap();
    let built = Options::default().preload_caps(None, Some(100), Some(20_000_000), None);
    assert_eq!(render(&manifest, &from_json).unwrap(), render(&manifest, &built).unwrap());
    let manifest = read(&contract().join("fixtures/preload-off/manifest.json"));
    let from_json = Options::from_json(&read(&contract().join("fixtures/preload-off/options.json"))).unwrap();
    assert_eq!(render(&manifest, &from_json).unwrap(), render(&manifest, &Options::default().preload(false)).unwrap());
    let invalid = Options::default().preload_caps(None, None, None, Some(9));
    assert!(matches!(render(&manifest, &invalid), Err(Error::Invalid(m)) if m == "gallery option preload is invalid"));
}

#[test]
fn text_builder_matches_json_options() {
    let dir = contract().join("fixtures/text");
    let manifest = read(&dir.join("manifest.json"));
    let from_json = Options::from_json(&read(&dir.join("options.json"))).unwrap();
    let built = Options::default()
        .credit(true)
        .deep_links(true)
        .wrap(false)
        .transition("slide")
        .dimension("theme", Some("Thème"), None, &[("light", Some("Clair"), None), ("dark", Some("Sombre"), None)])
        .text("label", "Captures d'écran")
        .text("open", "Agrandir « {title} »")
        .text("previous", "Écran précédent")
        .text("next", "Écran suivant")
        .text("close", "Fermer")
        .text("credit", "Captures d'écran par {link}")
        .text("and", " et ");
    assert_eq!(render(&manifest, &from_json).unwrap(), render(&manifest, &built).unwrap());
    let invalid = Options::default().text("title", "Shots");
    assert!(matches!(render(&manifest, &invalid), Err(Error::Invalid(m)) if m == "gallery option text is invalid"));
}

#[test]
fn search_zoom_and_new_badges_builders_match_json_options() {
    let dir = contract().join("fixtures/extras");
    let manifest = read(&dir.join("manifest.json"));
    let from_json = Options::from_json(&read(&dir.join("options.json"))).unwrap();
    let built = Options::default()
        .search_from(3)
        .zoom(false)
        .transition("crossfade")
        .transition_duration(400)
        .new_badges_days(14)
        .screen("billing", None, Some("Plans & invoices"))
        .text("search", "Find a screen")
        .text("empty", "Nothing found")
        .text("new", "Fresh")
        .text("change", "{title} changed: open it in VisualCI");
    assert_eq!(render(&manifest, &from_json).unwrap(), render(&manifest, &built).unwrap());
    // true: always a search box, and New badges for 30 days; false: neither.
    let model = build_model(&manifest, &Options::default().search(true).new_badges(true)).unwrap();
    assert_eq!((model.search, model.zoom, model.new_badges), (true, true, Some(30)));
    let model = build_model(&manifest, &Options::default().search(false).new_badges(false)).unwrap();
    assert_eq!((model.search, model.new_badges), (false, None));
    let invalid = Options::default().new_badges_days(3651);
    assert!(
        matches!(render(&manifest, &invalid), Err(Error::Invalid(m)) if m == "gallery option newBadges is invalid")
    );
    let invalid = Options::default().search_from(1_000_001);
    assert!(matches!(render(&manifest, &invalid), Err(Error::Invalid(m)) if m == "gallery option search is invalid"));
}

#[test]
fn versions_builder_matches_json_options() {
    let dir = contract().join("fixtures/versions-pinned");
    let manifest = read(&dir.join("manifest.json"));
    let from_json = Options::from_json(&read(&dir.join("options.json"))).unwrap();
    let built = Options::default().versions(true).title(None);
    assert_eq!(render(&manifest, &from_json).unwrap(), render(&manifest, &built).unwrap());
    // The setters write only what's set, as a site writing the options as JSON would; a None title is kept.
    let built = Options::default()
        .screen("billing", None, Some("Plans"))
        .group("app", None, Some("desktop"), None)
        .preload_caps(Some(2), None, None, None)
        .see_all("/shots", None)
        .dimension("lang", None, None, &[("en", Some("English"), None)])
        .versions(true);
    assert_eq!(
        options_json(&built),
        r#"{"dimensions":[{"key":"lang","values":[{"key":"en","label":"English"}]}],"groups":{"app":{"size":"desktop"}},"preload":{"fold":2},"screens":{"billing":{"caption":"Plans"}},"seeAll":{"href":"/shots"},"versions":true}"#
    );
    // Options other than the contract's, and null ones but the title, aren't carried; 3.0 is 3.
    let json = serde_json::json!({"title": null, "zoom": null, "headingLevel": 3.0, "ref": "v1", "versions": true});
    assert_eq!(options_json(&Options::from_json(&json).unwrap()), r#"{"headingLevel":3,"title":null,"versions":true}"#);
    // The strip has no Version switch.
    let model = build_model(&manifest, &Options::default().versions(true).layout("strip")).unwrap();
    assert_eq!(model.versions, None);
}

/// contract/refs.json: each manifest URL and ref gives exactly its URL, or is refused with its message.
#[test]
fn refs() {
    let cases = read(&contract().join("refs.json"));
    let mut checked = 0;
    for case in cases.as_array().unwrap() {
        let url = case["manifest"].as_str().unwrap();
        let reference = match &case["ref"] {
            Value::Null => None,
            Value::String(s) => Some(s.as_str()),
            // A ref that isn't a string (2) can't be passed in Rust: manifest_url takes an Option<&str>.
            _ => continue,
        };
        match (manifest_url(url, reference), case.get("url"), case.get("error")) {
            (Ok(got), Some(want), None) => assert_eq!(want.as_str().unwrap(), got, "{case}"),
            (Err(Error::Invalid(got)), None, Some(want)) => assert_eq!(want.as_str().unwrap(), got, "{case}"),
            (result, ..) => panic!("{case}: {result:?}"),
        }
        checked += 1;
    }
    assert_eq!(checked, cases.as_array().unwrap().len() - 1);
}

#[test]
fn gallery_displays_its_html() {
    let dir = contract().join("fixtures/single-group");
    let options = Options::from_json(&read(&dir.join("options.json"))).unwrap();
    let gallery = Gallery::from_json(&fs::read_to_string(dir.join("manifest.json")).unwrap(), &options).unwrap();
    assert_eq!(fs::read_to_string(dir.join("gallery.html")).unwrap(), gallery.to_string());
}

#[cfg(feature = "askama")]
#[test]
fn askama_doesnt_escape_it() {
    use askama::Template;
    #[derive(Template)]
    #[template(source = "<main>{{ gallery }}</main>", ext = "html")]
    struct Page {
        gallery: Gallery,
    }
    let dir = contract().join("fixtures/single-group");
    let options = Options::from_json(&read(&dir.join("options.json"))).unwrap();
    let gallery = Gallery::new(&read(&dir.join("manifest.json")), &options).unwrap();
    let html = Page { gallery: gallery.clone() }.render().unwrap();
    assert_eq!(format!("<main>{gallery}</main>"), html);
}

/// contract/screenshots: each case's exact HTML and Markdown, and each refusal's message.
#[test]
fn screenshots() {
    let dir = contract().join("screenshots");
    let manifest = read(&dir.join("manifest.json"));
    for path in listed(&dir.join("cases"), "json") {
        let options = ScreenshotOptions::from_json(&read(&path)).unwrap();
        let html = screenshot(&manifest, &options).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(fs::read_to_string(path.with_extension("html")).unwrap(), html, "{}", path.display());
        let markdown = screenshot_markdown(&manifest, &options).unwrap();
        assert_eq!(fs::read_to_string(path.with_extension("md")).unwrap(), markdown, "{}", path.display());
    }
    for path in listed(&dir.join("errors"), "json") {
        let want = fs::read_to_string(path.with_extension("message")).unwrap();
        let result = ScreenshotOptions::from_json(&read(&path)).and_then(|o| {
            let markdown = screenshot_markdown(&manifest, &o);
            assert!(markdown.is_err(), "{}: the Markdown form must refuse it too", path.display());
            screenshot(&manifest, &o)
        });
        match result {
            Err(Error::Invalid(message)) => assert_eq!(want, format!("{message}\n"), "{}", path.display()),
            other => panic!("{}: want a refusal, got {other:?}", path.display()),
        }
    }
}

#[test]
fn screenshot_builder() {
    let manifest = read(&contract().join("screenshots/manifest.json"));
    let built = ScreenshotOptions::new("overview").theme("dark").link(true).loading("eager");
    let json = ScreenshotOptions::from_json(
        &serde_json::json!({"screen": "overview", "theme": "dark", "link": true, "loading": "eager"}),
    )
    .unwrap();
    assert_eq!(screenshot(&manifest, &json).unwrap(), screenshot(&manifest, &built).unwrap());
}

#[test]
fn transition_builders_set_each_device() {
    let dir = contract().join("fixtures/widths");
    let manifest = read(&dir.join("manifest.json"));
    let from_json = Options::from_json(&read(&dir.join("options.json"))).unwrap();
    let built =
        Options::default().title(None).transition_on("desktop", "crossfade").transition_duration_on("mobile", 300);
    assert_eq!(render(&manifest, &from_json).unwrap(), render(&manifest, &built).unwrap());
    // One value for every device first, then one device of its own: the others keep the first.
    let model =
        build_model(&manifest, &Options::default().transition("crossfade").transition_on("mobile", "slide")).unwrap();
    assert_eq!(
        [model.transition.mobile.as_str(), model.transition.tablet.as_str(), model.transition.desktop.as_str()],
        ["slide", "crossfade", "crossfade"]
    );
    assert_eq!([model.transition_duration.mobile, model.transition_duration.desktop], [250, 150]);
    let invalid = Options::default().transition_on("watch", "slide");
    assert!(
        matches!(render(&manifest, &invalid), Err(Error::Invalid(m)) if m == "gallery option transition is invalid")
    );
}
