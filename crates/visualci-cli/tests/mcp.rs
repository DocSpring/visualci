//! `visualci mcp --local`, end to end over stdio as an MCP client drives it: `verify` compares, `list_snapshots` and
//! `get_snapshot` show the states and images, `accept_variant` and `undo_variant` write and take back a variant, and
//! `approve` makes new files the references, staged, through review's code: so it refuses a file that changed since
//! the comparison, exactly as `visualci review` does.
#![cfg(unix)]

mod common;
use common::{git, init, png};
#[path = "common/repo.rs"]
mod fixture;
use fixture::{repo, staged};

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use base64::Engine;
use serde_json::{Value, json};

/// The server and its pipes; closing stdin (dropping it) ends it.
struct Mcp {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Mcp {
    fn start(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_visualci"))
            .args(["mcp", "--local"])
            .current_dir(root)
            .env("VISUALCI_CACHE_DIR", root.join("../cache"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut mcp = Self { child, input, output, next: 1 };
        let hello = mcp.request(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }),
        );
        assert_eq!(hello["serverInfo"]["name"], "visualci-local", "{hello}");
        mcp.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        mcp
    }

    fn send(&mut self, message: &Value) {
        let input = self.input.as_mut().unwrap();
        writeln!(input, "{message}").unwrap();
        input.flush().unwrap();
    }

    /// Sends a request and returns its result, failing on a JSON-RPC error.
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        loop {
            let mut line = String::new();
            assert!(self.output.read_line(&mut line).unwrap() > 0, "the server closed stdout");
            let reply: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?} isn't JSON-RPC"));
            if reply["id"] == id {
                assert!(reply.get("error").is_none(), "{reply}");
                return reply["result"].clone();
            }
        }
    }

    /// Calls a tool: whether it failed, its text, and how many images it returned.
    fn call(&mut self, tool: &str, arguments: Value) -> (bool, String, usize) {
        let result = self.request("tools/call", json!({ "name": tool, "arguments": arguments }));
        let content = result["content"].as_array().cloned().unwrap_or_default();
        let text: Vec<&str> = content.iter().filter_map(|c| c["text"].as_str()).collect();
        let images = content.iter().filter(|c| c["type"] == "image").count();
        (result["isError"] == true, text.join("\n"), images)
    }

    /// The sizes of the images a tool returned.
    fn image_sizes(&mut self, tool: &str, arguments: Value) -> Vec<(u32, u32)> {
        let result = self.request("tools/call", json!({ "name": tool, "arguments": arguments }));
        let content = result["content"].as_array().cloned().unwrap_or_default();
        content
            .iter()
            .filter_map(|c| c["data"].as_str())
            .map(|data| {
                let bytes = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
                image::load_from_memory(&bytes).map(|i| (i.width(), i.height())).unwrap()
            })
            .collect()
    }

    /// A tool's JSON answer, failing when the tool did.
    fn json(&mut self, tool: &str, arguments: Value) -> Value {
        let (failed, text, _) = self.call(tool, arguments);
        assert!(!failed, "{tool}: {text}");
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{tool}: {e} in {text}"))
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        self.input.take();
        if !self.child.wait().is_ok_and(|s| s.success()) {
            self.child.kill().ok();
        }
    }
}

fn names(list: &Value) -> Vec<&str> {
    list.as_array().unwrap().iter().filter_map(Value::as_str).collect()
}

#[test]
fn an_agent_compares_looks_and_approves() {
    let (_dir, root) = repo();
    let mut mcp = Mcp::start(&root);
    let tools = mcp.request("tools/list", json!({}));
    let mut listed: Vec<&str> = tools["tools"].as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
    listed.sort_unstable();
    assert_eq!(
        listed,
        ["accept_variant", "approve", "get_snapshot", "list_snapshots", "reject", "undo_variant", "verify"]
    );
    let (failed, text, _) = mcp.call("list_snapshots", json!({}));
    assert!(failed && text.contains("call verify first"), "{text}");

    let run = mcp.json("verify", json!({}));
    assert_eq!(run["project"], "my-app");
    assert_eq!(names(&run["waiting"]), ["refs/home", "refs/new"]);
    let home = run["snapshots"].as_array().unwrap().iter().find(|e| e["name"] == "refs/home").unwrap();
    assert_eq!((home["state"].as_str(), home["changed_pages"].as_u64()), (Some("changed"), Some(1)));

    let (failed, text, images) = mcp.call("get_snapshot", json!({ "name": "refs/home" }));
    assert!(!failed, "{text}");
    assert_eq!(images, 3, "the changed page's reference, new and diff images");
    assert!(text.contains("\"position\": 0") && text.contains("Page 0, diff:"), "{text}");
    let (_, _, images) = mcp.call("get_snapshot", json!({ "id": home["id"], "images": "head", "max_width": 20 }));
    assert_eq!(images, 1);
    let (failed, text, _) = mcp.call("get_snapshot", json!({ "name": "../../etc/passwd" }));
    assert!(failed && text.contains("No snapshot"), "{text}");

    mcp.json("accept_variant", json!({ "name": "refs/home", "position": 0 }));
    assert!(root.join("refs/home.v2.png").exists());
    assert!(staged(&root).contains("refs/home.v2.png"));
    let (failed, text, _) = mcp.call("accept_variant", json!({ "name": "refs/same", "position": 0 }));
    assert!(failed && text.contains("Only a changed page"), "{text}");
    let undone = mcp.json("undo_variant", json!({ "name": "refs/home" }));
    assert!(!root.join("refs/home.v2.png").exists() && !staged(&root).contains("home.v2"));
    assert_eq!(names(&undone["waiting"]), ["refs/home", "refs/new"]);

    let approved = mcp.json("approve", json!({ "only": "added" }));
    assert_eq!(names(&approved["approved"]), ["refs/new"]);
    assert_eq!(names(&approved["waiting"]), ["refs/home"]);
    assert_eq!(std::fs::read(root.join("refs/new.png")).unwrap(), std::fs::read(root.join("out/new.png")).unwrap());
    assert!(staged(&root).lines().any(|l| l == "refs/new.png"));
    let (failed, text, _) = mcp.call("approve", json!({ "snapshots": ["refs/same"] }));
    assert!(failed && text.contains("Nothing waiting"), "{text}");
}

#[test]
fn approving_refuses_files_that_changed_since_verify() {
    let (_dir, root) = repo();
    let mut mcp = Mcp::start(&root);
    mcp.json("verify", json!({}));
    // The tests ran again after the comparison: the agent hasn't seen this file.
    png(&root.join("out/home.png"), [255, 0, 0], 0);
    let (failed, text, _) = mcp.call("approve", json!({ "snapshots": ["refs/home"] }));
    assert!(failed && text.starts_with("Changed since you looked") && text.ends_with("Call verify to compare again."));
    let (failed, _, _) = mcp.call("accept_variant", json!({ "name": "refs/home", "position": 0 }));
    assert!(failed);
    assert_ne!(std::fs::read(root.join("refs/home.png")).unwrap(), std::fs::read(root.join("out/home.png")).unwrap());
    assert!(!root.join("refs/home.v2.png").exists() && staged(&root).is_empty());
    let rejected = mcp.json("reject", json!({ "all": true }));
    assert_eq!(names(&rejected["rejected"]), ["refs/home", "refs/new"], "rejecting writes nothing, so it still works");
    // A fresh comparison sees the new file, and approving it works.
    mcp.json("verify", json!({}));
    mcp.json("approve", json!({ "snapshots": ["refs/home"] }));
    assert_eq!(git(&root, &["diff", "--cached", "--name-only"]).trim(), "refs/home.png");
}

#[test]
fn only_local_for_now() {
    let out = Command::new(env!("CARGO_BIN_EXE_visualci")).arg("mcp").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("visualci mcp --local"));
}

/// Commits what's in `root`, references included, as the commit before the change.
fn commit(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "references"]);
}

#[test]
fn rejecting_takes_back_what_approving_wrote() {
    let (_dir, root) = repo();
    commit(&root);
    let committed = std::fs::read(root.join("refs/home.png")).unwrap();
    let mut mcp = Mcp::start(&root);
    mcp.json("verify", json!({}));
    let (failed, text, _) = mcp.call("approve", json!({}));
    assert!(failed && text.contains("all: true"), "approving everything is asked for: {text}");
    mcp.json("approve", json!({ "all": true }));
    assert!(root.join("refs/new.png").exists());
    assert_ne!(std::fs::read(root.join("refs/home.png")).unwrap(), committed);
    let rejected = mcp.json("reject", json!({ "snapshots": ["refs/home", "refs/new"] }));
    assert_eq!(names(&rejected["rejected"]), ["refs/home", "refs/new"]);
    assert_eq!(std::fs::read(root.join("refs/home.png")).unwrap(), committed, "back as HEAD has it");
    assert!(!root.join("refs/new.png").exists(), "a reference HEAD doesn't have is deleted");
    assert_eq!(staged(&root), "", "and nothing is left staged");
}

#[test]
fn undo_refuses_a_variant_that_changed_and_keeps_it_for_later() {
    let (_dir, root) = repo();
    let mut mcp = Mcp::start(&root);
    mcp.json("verify", json!({}));
    mcp.json("accept_variant", json!({ "name": "refs/home", "position": 0 }));
    let variant = root.join("refs/home.v2.png");
    let written = std::fs::read(&variant).unwrap();
    std::fs::write(&variant, b"someone's edit").unwrap();
    let (failed, text, _) = mcp.call("undo_variant", json!({ "name": "refs/home" }));
    assert!(failed && text.contains("changed since it was written"), "{text}");
    assert_eq!(std::fs::read(&variant).unwrap(), b"someone's edit", "not deleted");
    std::fs::write(&variant, &written).unwrap();
    mcp.json("undo_variant", json!({ "name": "refs/home" }));
    assert!(!variant.exists(), "the record was kept, so undo works once the file is back");
}

#[test]
fn names_ids_and_positions_are_checked() {
    let (_dir, root) = repo();
    let mut mcp = Mcp::start(&root);
    let run = mcp.json("verify", json!({}));
    let home_id = run["snapshots"].as_array().unwrap().iter().find(|e| e["name"] == "refs/home").unwrap()["id"].clone();
    let (failed, text, _) = mcp.call("get_snapshot", json!({ "id": "refs/home" }));
    assert!(failed && text.contains("No snapshot"), "an id is only an id: {text}");
    let (failed, text, _) = mcp.call("get_snapshot", json!({ "name": home_id }));
    assert!(failed && text.contains("No snapshot"), "a name is only a name: {text}");
    let (failed, text, _) = mcp.call("approve", json!({ "snapshots": ["refs/home", "refs/nope"] }));
    assert!(failed && text.contains("refs/nope"), "{text}");
    assert_eq!(staged(&root), "", "nothing approved when one name is wrong");
    let (failed, text, _) = mcp.call("accept_variant", json!({ "id": home_id, "position": u32::MAX }));
    assert!(failed && text.contains("That page isn't in this run"), "{text}");
    mcp.json("approve", json!({ "snapshots": [home_id] }));
    assert_eq!(staged(&root).trim(), "refs/home.png");
}

#[test]
fn images_are_fitted_and_refused_safely() {
    let (_dir, root) = repo();
    let tall = |path: &Path, rgb: [u8; 3]| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        image::RgbImage::from_pixel(100, 9_000, image::Rgb(rgb)).save(path).unwrap();
    };
    tall(&root.join("refs/tall.png"), [255, 255, 255]);
    tall(&root.join("out/tall.png"), [250, 250, 250]);
    let mut mcp = Mcp::start(&root);
    mcp.json("verify", json!({}));
    let sizes = mcp.image_sizes("get_snapshot", json!({ "name": "refs/tall", "max_width": 99_999 }));
    assert_eq!(sizes.len(), 3);
    assert!(sizes.iter().all(|&(w, h)| h <= 8_000 && w <= 100), "fitted in the box: {sizes:?}");
    let sizes = mcp.image_sizes("get_snapshot", json!({ "name": "refs/home", "images": "head", "max_width": 20 }));
    assert_eq!(sizes, [(20, 15)]);
    // A copy that isn't an image is never sent as it is
    let results = root.join(".visualci/files");
    for entry in walk(&results) {
        if entry.to_string_lossy().contains("-new.") {
            std::fs::write(&entry, b"not a png").unwrap();
        }
    }
    let (failed, text, images) = mcp.call("get_snapshot", json!({ "name": "refs/home", "images": "head" }));
    assert!(!failed && images == 0 && text.contains("not shown"), "{text}");
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() { out.extend(walk(&path)) } else { out.push(path) }
    }
    out
}

#[test]
fn a_rejection_in_a_subfolder_restores_the_committed_reference() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    init(&root, "");
    let app = root.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(
        app.join("visualci.yml"),
        "local:\n  snapshots:\n    - new: out/{path}\n      reference: refs/{path}\n",
    )
    .unwrap();
    png(&app.join("refs/home.png"), [255, 255, 255], 0);
    commit(&root);
    let committed = std::fs::read(app.join("refs/home.png")).unwrap();
    png(&app.join("out/home.png"), [255, 255, 255], 9);
    let index = |path: &str| git(&root, &["ls-files", "-s", "--", path]);
    let entry = |file: &str| format!("100644 {} 0\t", git(&root, &["hash-object", file]).trim());
    let committed_entry = index("app/refs/home.png");
    let mut mcp = Mcp::start(&app);
    mcp.json("verify", json!({}));

    mcp.json("approve", json!({ "snapshots": ["refs/home"] }));
    assert_eq!(staged(&root).trim(), "app/refs/home.png");
    assert_eq!(index("app/refs/home.png"), format!("{}app/refs/home.png\n", entry("app/out/home.png")));
    mcp.json("reject", json!({ "snapshots": ["refs/home"] }));
    assert_eq!(std::fs::read(app.join("refs/home.png")).unwrap(), committed, "restored from app/, not deleted");
    assert_eq!(index("app/refs/home.png"), committed_entry);
    assert_eq!(staged(&root), "");

    mcp.json("accept_variant", json!({ "name": "refs/home", "position": 0 }));
    assert_eq!(index("app/refs/home.v2.png"), format!("{}app/refs/home.v2.png\n", entry("app/out/home.png")));
    assert_eq!(index("app/refs/home.png"), committed_entry, "the reference itself stays as committed");
    mcp.json("undo_variant", json!({ "name": "refs/home" }));
    assert_eq!(index("app/refs/home.v2.png"), "");
    assert!(!app.join("refs/home.v2.png").exists());
    assert_eq!(staged(&root), "");
}

#[test]
fn the_lock_is_outside_the_results_folder() {
    let (_dir, root) = repo();
    // What an earlier run left: verify's .gitignore and an old lock, with no manifest
    std::fs::create_dir_all(root.join(".visualci")).unwrap();
    std::fs::write(root.join(".visualci/.gitignore"), "*\n").unwrap();
    std::fs::write(root.join(".visualci/.lock"), "").unwrap();
    let mut mcp = Mcp::start(&root);
    mcp.json("verify", json!({}));
    mcp.json("approve", json!({ "only": "added" }));
    assert!(root.join(".git/visualci.lock").exists(), "the write lock is in the git directory");
    assert!(!root.join(".visualci/.lock").exists(), "and not where verify clears");
}

#[test]
fn rejecting_a_new_in_place_file_after_approving_only_unstages_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("my-app");
    init(&root, "local:\n  snapshots:\n    - references: \"shots/*.png\"\n      against: git\n");
    png(&root.join("shots/old.png"), [255, 255, 255], 0);
    commit(&root);
    png(&root.join("shots/new.png"), [0, 255, 0], 0);
    let mut mcp = Mcp::start(&root);
    mcp.json("verify", json!({}));
    mcp.json("approve", json!({ "only": "added" }));
    assert_eq!(staged(&root).trim(), "shots/new.png");
    mcp.json("reject", json!({ "only": "added" }));
    assert_eq!(staged(&root), "", "unstaged");
    assert!(root.join("shots/new.png").is_file(), "and the tool's file is left for the person");
}
