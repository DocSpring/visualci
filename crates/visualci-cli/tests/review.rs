//! `visualci review`'s server, end to end: the link's token (sent as a header) is the only way in, a foreign Host is refused, the build and
//! snapshot answers have the app's shapes, images are served by id, "Also accept this version" writes and stages a
//! variant (and Undo takes it back), and approving makes the new files the references, staged.
#![cfg(unix)]

mod common;
use common::{git, init, png};

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use reqwest::blocking::{Client, RequestBuilder};
use serde_json::Value;

/// The server, stopped when dropped: by SIGINT, as Ctrl-C stops it, so it exits normally (and a coverage build
/// writes what it ran).
struct Server {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
    base: String,
    token: String,
}

impl Server {
    /// Stops it as Ctrl-C does: its exit status and what it printed after the link.
    fn stop(&mut self) -> (Option<i32>, String) {
        let stopped = Command::new("kill").args(["-INT", &self.child.id().to_string()]).status();
        if !stopped.is_ok_and(|s| s.success()) {
            self.child.kill().ok();
        }
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut self.out, &mut rest).ok();
        (self.child.wait().ok().and_then(|s| s.code()), rest)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.stop();
        }
    }
}

fn serve(root: &Path) -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_visualci"))
        .args(["review", "--port", "0"])
        .current_dir(root)
        .env("VISUALCI_CACHE_DIR", root.join("../cache"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let link = line.trim().rsplit(' ').next().unwrap().to_string();
    let (base, token) = link.split_once("/#t=").unwrap_or_else(|| panic!("no link in {line:?}"));
    Server { child, out, base: base.into(), token: token.into() }
}

/// What the page does with the link: keeps the token and sends it in a header.
struct Session<'a> {
    server: &'a Server,
    client: Client,
}

fn sign_in(server: &Server) -> Session<'_> {
    Session { server, client: Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap() }
}

impl Session<'_> {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server.base)
    }
    fn get(&self, path: &str) -> RequestBuilder {
        self.client.get(self.url(path)).bearer_auth(&self.server.token)
    }
    fn json(&self, path: &str) -> Value {
        let r = self.get(path).send().unwrap();
        assert_eq!(r.status().as_u16(), 200, "{path}");
        r.json().unwrap()
    }
    fn change(&self, method: reqwest::Method, path: &str, body: Value) -> reqwest::blocking::Response {
        self.client.request(method, self.url(path)).bearer_auth(&self.server.token).json(&body).send().unwrap()
    }
}

fn repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("my-app");
    init(&root, "local:\n  snapshots:\n    - new: out/{path}\n      reference: refs/{path}\n");
    png(&root.join("refs/home.png"), [255, 255, 255], 0);
    png(&root.join("refs/same.png"), [0, 0, 255], 0);
    png(&root.join("out/home.png"), [255, 255, 255], 9);
    png(&root.join("out/same.png"), [0, 0, 255], 0);
    png(&root.join("out/new.png"), [0, 255, 0], 0);
    (dir, root)
}

fn staged(root: &Path) -> String {
    git(root, &["diff", "--cached", "--name-only"])
}

/// The one build `visualci review` serves.
const BUILD_PATH: &str = "/api/ui/orgs/local/projects/my-app/builds/1";

/// The build's rows, as the build page reads them.
fn snapshots(s: &Session<'_>) -> Vec<Value> {
    s.json(BUILD_PATH)["snapshots"].as_array().unwrap().clone()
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
    assert!(said.contains("Approved 2 snapshots: the new references are staged."), "{said}");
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
