//! `visualci review`'s server, end to end: the link's token (sent as a header) is the only way in, a foreign Host is refused, the build and
//! snapshot answers have the app's shapes, images are served by id, "Also accept this version" writes and stages a
//! variant (and Undo takes it back), and approving makes the new files the references, staged.
#![cfg(unix)]

mod common;
use common::{git, init, png};
#[path = "common/repo.rs"]
mod fixture;
use fixture::{repo, staged};
#[path = "common/server.rs"]
mod server;
use server::{BUILD_PATH, Server, serve_opening, serve_with, sign_in, snapshots};

use std::path::Path;

use reqwest::blocking::Client;
use serde_json::Value;

/// `visualci review` in `root`, once it has printed its link.
fn serve(root: &Path) -> Server {
    serve_with(root, &[], &[])
}

/// Commits everything in `root` as its references.
fn commit(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "references"]);
}

#[test]
fn refuses_anyone_without_the_link() {
    let (_dir, root) = repo();
    let server = serve(&root);
    let client = Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let me = format!("{}/api/ui/me", server.base);
    assert_eq!(client.get(&me).send().unwrap().status().as_u16(), 401);
    let query = client.get(format!("{me}?t={}", server.token)).send().unwrap();
    assert_eq!(query.status().as_u16(), 401, "the token only counts in its header");
    let page = client.get(format!("{}/", server.base)).send().unwrap();
    assert!(page.headers().get("set-cookie").is_none(), "no cookies, for any port to pick up");
    let rebound = client.get(&me).header("host", "attacker.example").bearer_auth(&server.token).send().unwrap();
    assert_eq!(rebound.status().as_u16(), 421);
    let s = sign_in(&server);
    let r = s.get("/api/ui/me").send().unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert!(r.headers().get("access-control-allow-origin").is_none());
    let info = s.json("/api/local/info");
    assert_eq!(info["project"].as_str(), Some("my-app"));
    assert_eq!(info["build"], "/local/my-app/builds/1");
    let path = "/api/ui/orgs/local/projects/my-app/builds/1/review";
    let foreign = s.client.post(s.url(path)).bearer_auth(&server.token).header("origin", "https://evil.example");
    assert_eq!(foreign.json(&serde_json::json!({})).send().unwrap().status().as_u16(), 403);
}

/// It opens its link in the browser (as `visualci login` does), and `--no-open` only prints it.
#[test]
fn opens_the_link_unless_told_not_to() {
    let (dir, root) = repo();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let opened = dir.path().join("opened");
    for opener in ["xdg-open", "open"] {
        let script = bin.join(opener);
        std::fs::write(&script, format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n", opened.display())).unwrap();
        let mut p = std::fs::metadata(&script).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut p, 0o755);
        std::fs::set_permissions(&script, p).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let envs = [("PATH", path.as_str()), ("DISPLAY", ":99")];
    let mut quiet = serve_with(&root, &[], &envs);
    quiet.stop();
    assert!(!opened.exists(), "--no-open opened {:?}", std::fs::read_to_string(&opened));
    let mut server = serve_opening(&root, &[], &envs);
    let link = format!("{}/#t={}", server.base, server.token);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !opened.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    server.stop();
    assert_eq!(std::fs::read_to_string(&opened).unwrap().trim(), link);
}

/// Ctrl-C the moment the link appears stops it as it would later: it exits 0, never killed by the signal.
#[test]
fn ctrl_c_right_after_the_link_stops_it_cleanly() {
    let (_dir, root) = repo();
    for _ in 0..5 {
        let (code, said) = serve(&root).stop();
        assert_eq!(code, Some(0), "{said}");
    }
}

#[test]
fn approving_refuses_files_that_changed_since_the_comparison() {
    let (_dir, root) = repo();
    let mut server = serve(&root);
    let s = sign_in(&server);
    let build = s.json(BUILD_PATH);
    let home = build["snapshots"].as_array().unwrap().iter().find(|r| r["name"] == "refs/home").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    // The tests ran again while the page was open: the new file isn't what the reviewer saw.
    png(&root.join("out/home.png"), [255, 0, 0], 0);
    let variant = format!("{BUILD_PATH}/snapshots/{home}/pages/0/variant");
    let r = s.change(reqwest::Method::POST, &variant, Value::Null);
    assert_eq!(r.status().as_u16(), 409);
    let r = s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), serde_json::json!({"action": "approve"}));
    assert_eq!(r.status().as_u16(), 409);
    assert!(r.json::<Value>().unwrap()["error"].as_str().unwrap().starts_with("Changed since you looked"));
    let reference = std::fs::read(root.join("refs/home.png")).unwrap();
    assert_ne!(reference, std::fs::read(root.join("out/home.png")).unwrap(), "the reference is untouched");
    assert!(!root.join("refs/home.v2.png").exists(), "and no variant");
    assert!(!root.join("refs/new.png").exists(), "nothing approved");
    let reject = serde_json::json!({"action": "reject", "only": "added"});
    let r = s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), reject);
    assert_eq!(r.status().as_u16(), 200, "rejecting writes nothing, so it still works");
    let bad = s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), serde_json::json!({"action": "maybe"}));
    assert_eq!(bad.status().as_u16(), 422);
    let ignore = format!("{BUILD_PATH}/snapshots/{home}/pages/0/ignore");
    assert_eq!(s.change(reqwest::Method::POST, &ignore, Value::Null).status().as_u16(), 404);
    assert_eq!(s.get(&format!("{BUILD_PATH}/snapshots/nope")).send().unwrap().status().as_u16(), 404);
    drop(s);
    let (code, said) = server.stop();
    assert_eq!(code, Some(1), "a rejected snapshot fails the run: {said}");
    assert!(said.contains("Rejected 1 to fix:\n  refs/new\n") && !said.contains("Approved"), "{said}");
}

#[test]
fn review_variants_and_approval() {
    let (_dir, root) = repo();
    let mut server = serve(&root);
    let s = sign_in(&server);

    let project = s.json("/api/ui/orgs/local/projects/my-app");
    assert_eq!(project["project"]["slug"], "my-app");
    let build = s.json(BUILD_PATH);
    assert_eq!(build["build"]["review_state"], "pending");
    assert_eq!(build["build"]["stats"]["changed"], 1);
    assert_eq!(build["build"]["stats"]["added"], 1);
    let rows = build["snapshots"].as_array().unwrap();
    let state = |name: &str| rows.iter().find(|r| r["name"] == name).unwrap()["state"].as_str().unwrap().to_string();
    let states = (state("refs/home"), state("refs/new"), state("refs/same"));
    assert_eq!(states, ("changed".into(), "added".into(), "unchanged".into()));
    let home = rows.iter().find(|r| r["name"] == "refs/home").unwrap()["id"].as_str().unwrap().to_string();

    let detail = s.json(&format!("{BUILD_PATH}/snapshots/{home}"));
    let page = &detail["pages"][0];
    assert_eq!((page["op"].as_str(), page["state"].as_str()), (Some("changed"), Some("changed")));
    assert_eq!(page["diff"]["changed_pixels"], 9);
    for side in ["head_url", "base_url", "overlay_url"] {
        let r = s.get(page[side].as_str().unwrap()).send().unwrap();
        assert_eq!(r.status().as_u16(), 200, "{side}");
        assert_eq!(r.headers()["content-type"], "image/png");
    }
    let unknown = "/api/local/images/nope/0/head";
    assert_eq!(s.get(unknown).send().unwrap().status().as_u16(), 404);
    let unsigned = page["head_url"].as_str().unwrap().split('?').next().unwrap().to_string();
    let plain = s.client.get(s.url(&unsigned)).send().unwrap();
    assert_eq!(plain.status().as_u16(), 401, "an image needs its signature (or the header)");

    let variant = format!("{BUILD_PATH}/snapshots/{home}/pages/0/variant");
    assert_eq!(s.change(reqwest::Method::POST, &variant, Value::Null).status().as_u16(), 200);
    assert!(root.join("refs/home.v2.png").is_file());
    assert!(staged(&root).contains("refs/home.v2.png"));
    assert_eq!(s.json(BUILD_PATH)["build"]["stats"]["changed"], 0);
    assert_eq!(s.change(reqwest::Method::DELETE, &variant, Value::Null).status().as_u16(), 200);
    assert!(!root.join("refs/home.v2.png").exists());
    assert_eq!(s.json(BUILD_PATH)["build"]["stats"]["changed"], 1);

    let r = s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), serde_json::json!({"action": "approve"}));
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(r.json::<Value>().unwrap()["review_state"], "approved");
    assert_eq!(std::fs::read(root.join("refs/home.png")).unwrap(), std::fs::read(root.join("out/home.png")).unwrap());
    assert!(root.join("refs/new.png").is_file());
    let staged = staged(&root);
    assert!(staged.contains("refs/home.png") && staged.contains("refs/new.png"), "{staged}");
    let local = &s.json(BUILD_PATH)["build"]["local"];
    assert_eq!(local["references"], "refs");
    assert_eq!(local["staged"], serde_json::json!(["refs/home.png", "refs/new.png"]));
    drop(s);
    let (code, said) = server.stop();
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("Approved 2 snapshots: their references are updated and staged."), "{said}");
}

#[test]
fn in_place_rejecting_restores_and_a_variant_puts_the_reference_back() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("my-app");
    init(&root, "local:\n  snapshots:\n    - references: \"shots/*.png\"\n      against: git\n");
    for name in ["a", "b"] {
        png(&root.join(format!("shots/{name}.png")), [255, 255, 255], 0);
    }
    commit(&root);
    let committed = std::fs::read(root.join("shots/a.png")).unwrap();
    // The tool updated both in place
    png(&root.join("shots/a.png"), [255, 255, 255], 5);
    png(&root.join("shots/b.png"), [255, 255, 255], 6);
    let updated_b = std::fs::read(root.join("shots/b.png")).unwrap();

    let server = serve(&root);
    let s = sign_in(&server);
    let rows = snapshots(&s);
    let id = |name: &str| rows.iter().find(|r| r["name"] == name).unwrap()["id"].as_str().unwrap().to_string();

    let reject = serde_json::json!({"action": "reject", "snapshot_ids": [id("shots/a")]});
    assert_eq!(s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), reject).status().as_u16(), 200);
    assert_eq!(std::fs::read(root.join("shots/a.png")).unwrap(), committed, "rejecting puts git's reference back");

    let variant = format!("{BUILD_PATH}/snapshots/{}/pages/0/variant", id("shots/b"));
    assert_eq!(s.change(reqwest::Method::POST, &variant, Value::Null).status().as_u16(), 200);
    assert_eq!(std::fs::read(root.join("shots/b.v2.png")).unwrap(), updated_b, "the new image is the variant");
    assert_eq!(std::fs::read(root.join("shots/b.png")).unwrap(), committed, "and the reference is git's again");
    assert!(git(&root, &["diff", "--cached", "--name-status"]).contains("A\tshots/b.v2.png"));
    assert_eq!(s.change(reqwest::Method::DELETE, &variant, Value::Null).status().as_u16(), 200);
    assert_eq!(std::fs::read(root.join("shots/b.png")).unwrap(), updated_b, "Undo puts the new image back");
    assert!(!root.join("shots/b.v2.png").exists());
}

#[test]
fn a_reference_named_like_a_pattern_is_only_ever_that_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("my-app");
    init(&root, "local:\n  snapshots:\n    - references: \"s/*.png\"\n      against: git\n");
    // `a[b].png` as a pattern matches `ab.png` (pytest-mpl names baselines like `test_plot[dark].png`)
    for name in ["a[b]", "ab", "a"] {
        png(&root.join(format!("s/{name}.png")), [255, 255, 255], 0);
    }
    commit(&root);
    let committed = std::fs::read(root.join("s/a[b].png")).unwrap();
    for (name, dirty) in [("a[b]", 5), ("ab", 6), ("a", 7)] {
        png(&root.join(format!("s/{name}.png")), [255, 255, 255], dirty);
    }
    let updated = |name: &str| std::fs::read(root.join(format!("s/{name}.png"))).unwrap();
    let (ab, a) = (updated("ab"), updated("a"));

    let server = serve(&root);
    let s = sign_in(&server);
    let rows = snapshots(&s);
    let id = rows.iter().find(|r| r["name"] == "s/a[b]").unwrap()["id"].as_str().unwrap().to_string();

    let approve = serde_json::json!({"action": "approve", "snapshot_ids": [id]});
    assert_eq!(s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), approve).status().as_u16(), 200);
    assert_eq!(git(&root, &["diff", "--cached", "--name-only"]), "s/a[b].png\n", "approving stages only a[b]");

    let reject = serde_json::json!({"action": "reject", "snapshot_ids": [id]});
    assert_eq!(s.change(reqwest::Method::POST, &format!("{BUILD_PATH}/review"), reject).status().as_u16(), 200);
    assert_eq!(updated("a[b]"), committed, "rejecting puts a[b] back");
    assert_eq!((updated("ab"), updated("a")), (ab, a), "and only a[b]");
    assert_eq!(git(&root, &["diff", "--cached", "--name-only"]), "", "nothing is left staged");
}
