use serde_json::json;

use super::*;
use crate::local::Mapping;

fn mappings() -> Vec<Compiled> {
    let files = Mapping {
        new: Some("out/{path}".into()),
        reference: Some("refs/{path}".into()),
        complete: true,
        ..Mapping::default()
    };
    let git = Mapping { references: Some("tests/**/*.png".into()), against: Some("git".into()), ..Mapping::default() };
    vec![files.compile().unwrap(), git.compile().unwrap()]
}

fn good() -> serde_json::Value {
    json!({
        "version": 1,
        "passed": false,
        "snapshots": [
            {
                "name": "refs/home", "kind": "image", "state": "changed", "mapping": 0,
                "reference": "refs/home.png", "source": "out/home.png",
                "pages": [{"page": 1, "state": "changed", "new_file": "files/0001/1-new.png",
                           "reference_file": "files/0001/1-reference.png", "diff_file": "files/0001/1-diff.png"}]
            },
            {
                "name": "refs/gone", "kind": "pdf", "state": "removed", "mapping": 0, "reference": "refs/gone.pdf",
                "pages": [{"page": 2, "state": "removed", "reference_file": "files/0002/2-reference.png"}]
            },
            {
                "name": "tests/a-snapshots/x", "kind": "image", "state": "added", "mapping": 1,
                "reference": "tests/a-snapshots/x.png", "source": "tests/a-snapshots/x.png", "pages": []
            }
        ]
    })
}

fn check(value: &serde_json::Value) -> Result<(), String> {
    serde_json::from_value::<Manifest>(value.clone()).unwrap().check(&mappings())
}

#[test]
fn a_manifest_verify_writes_passes() {
    check(&good()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(MANIFEST), good().to_string()).unwrap();
    let m = Manifest::read(dir.path(), &mappings()).unwrap();
    assert_eq!(m.waiting().count(), 3);
    assert_eq!(copy_path(dir.path(), "files/0001/1-new.png"), dir.path().join("files").join("0001").join("1-new.png"));
}

#[test]
fn merged_shards_move_their_copies_under_their_name() {
    let mut m: Manifest = serde_json::from_value(good()).unwrap();
    m.prefix("2").unwrap();
    assert_eq!(m.snapshots[0].pages[0].new_file.as_deref(), Some("shards/2/files/0001/1-new.png"));
    m.check(&mappings()).unwrap();
    assert!(m.prefix("../x").is_err() && m.prefix("").is_err());
}

#[test]
fn no_path_from_elsewhere_is_trusted() {
    let cases: &[(&str, serde_json::Value, &str)] = &[
        ("/snapshots/0/pages/0/new_file", json!("/etc/hostname"), "isn't a plain relative path"),
        ("/snapshots/0/pages/0/new_file", json!("files/0001/../../../etc/hostname"), "isn't a plain relative path"),
        ("/snapshots/0/pages/0/reference_file", json!("files/0001/2-reference.png"), "isn't one verify writes"),
        ("/snapshots/0/pages/0/new_file", json!("shards/../files/0001/1-new.png"), "isn't a plain relative path"),
        ("/snapshots/0/pages/0/new_file", json!("shards/a/b/files/0001/1-new.png"), "isn't one verify writes"),
        ("/snapshots/0/pages/0/new_file", json!("files//1-new.png"), "isn't a plain relative path"),
        ("/snapshots/0/pages/0/new_file", json!("files/0001/1-new.png\\..\\..\\x.png"), "isn't a plain relative path"),
        ("/snapshots/0/pages/0/new_file", json!("files/0001/1-new.PNG"), "isn't one verify writes"),
        ("/snapshots/0/pages/0/new_file", json!("files/0001/1-new.sh"), "isn't one verify writes"),
        ("/snapshots/0/pages/0/diff_file", json!("files/0001/1-diff.jpg"), "isn't one verify writes"),
        ("/snapshots/0/name", json!("../x"), "isn't its reference's"),
        ("/snapshots/0/reference", json!("../x.png"), "isn't a plain relative path"),
        ("/snapshots/0/reference", json!("/etc/hostname"), "isn't a plain relative path"),
        ("/snapshots/0/reference", json!("refs/a\nb.png"), "isn't a plain relative path"),
        ("/snapshots/0/source", json!("out/../.github/x.png"), "isn't a plain relative path"),
        ("/snapshots/0/reference", json!(".github/workflows/ci.png"), "doesn't give the reference"),
        ("/snapshots/2/reference", json!("src/x.png"), "doesn't give the reference"),
        ("/snapshots/0/mapping", json!(7), "no mapping 7"),
        ("/snapshots/0/pages/0/page", json!(2), "an image has one page"),
    ];
    for (pointer, value, expected) in cases {
        let mut m = good();
        *m.pointer_mut(pointer).unwrap() = value.clone();
        if let Some(snapshot) = pointer.strip_suffix("/reference") {
            *m.pointer_mut(&format!("{snapshot}/name")).unwrap() = json!(name_of(value.as_str().unwrap()));
        }
        let err = check(&m).unwrap_err();
        assert!(err.contains(expected), "{pointer} = {value}: {err}");
    }
    let mut renamed = good();
    renamed["snapshots"][0]["name"] = json!("../x");
    renamed["snapshots"][0]["pages"][0]["new_file"] = json!("/etc/hostname");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(MANIFEST), renamed.to_string()).unwrap();
    assert!(Manifest::read(dir.path(), &mappings()).is_err(), "read refuses it too");
    let mut old = good();
    old["version"] = json!(2);
    std::fs::write(dir.path().join(MANIFEST), old.to_string()).unwrap();
    assert!(Manifest::read(dir.path(), &mappings()).unwrap_err().contains("version 2"));
}

#[test]
fn a_documents_new_file_copy_is_only_ever_new_pdf_in_its_folder() {
    let with = |kind: &str, result: &str| {
        let mut m = good();
        m["snapshots"][0]["kind"] = json!(kind);
        m["snapshots"][0]["result"] = json!(result);
        check(&m)
    };
    with("pdf", "files/0001/new.pdf").unwrap();
    with("pdf", "shards/a-1/files/0001/new.pdf").unwrap();
    for bad in
        ["files/0001/new.png", "files/0001/../new.pdf", "/files/0001/new.pdf", "elsewhere/new.pdf", "files/x/new.pdf"]
    {
        assert!(with("pdf", bad).is_err(), "{bad}");
    }
    assert!(with("image", "files/0001/new.pdf").is_err(), "an image's copy is its page's");
    let mut m: Manifest = serde_json::from_value(good()).unwrap();
    m.snapshots[1].result = Some("files/0002/new.pdf".into());
    m.prefix("2").unwrap();
    assert_eq!(m.snapshots[1].result.as_deref(), Some("shards/2/files/0002/new.pdf"));
}
