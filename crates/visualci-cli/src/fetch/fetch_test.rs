//! Tests of `visualci fetch`: the providers against a stub server, and what it refuses to write.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use super::archive::{Budget, Limits, extract_zip, relative};
use super::*;

/// One request the stub saw: its path with the query, and its headers (lowercase names).
#[derive(Clone, Debug)]
struct Seen {
    target: String,
    headers: HashMap<String, String>,
}

type Routes = HashMap<String, (u16, Vec<(String, String)>, Vec<u8>)>;

/// One path the stub answers: its status, headers and body.
type Route = (String, u16, Vec<(String, String)>, Vec<u8>);

fn route(path: &str, status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> Route {
    let headers = headers.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
    (path.to_string(), status, headers, body)
}

/// A server answering each path (with its query) from `routes`, else 404. `{base}` in a header or body is its own
/// address. Returns the address and what it saw.
fn stub(routes: Vec<Route>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let routes: Routes = routes
        .into_iter()
        .map(|(p, s, h, b)| {
            let h = h.into_iter().map(|(k, v)| (k, v.replace("{base}", &base))).collect();
            let b = String::from_utf8(b.clone()).map_or(b, |t| t.replace("{base}", &base).into_bytes());
            (p, (s, h, b))
        })
        .collect();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let target = first.split(' ').nth(1).unwrap_or_default().to_string();
            let mut headers = HashMap::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
            log.lock().unwrap().push(Seen { target: target.clone(), headers });
            let (status, extra, body) = routes.get(&target).cloned().unwrap_or((404, vec![], b"{}".to_vec()));
            let mut head = format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n", body.len());
            for (k, v) in extra {
                head.push_str(&format!("{k}: {v}\r\n"));
            }
            head.push_str("\r\n");
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (base, seen)
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
    out.into_inner()
}

/// visualci.yml's mapping in these tests: the tests write `out/<path>`, the references are `refs/<path>`.
fn mappings() -> Vec<visualci_core::local::Compiled> {
    let m = visualci_core::local::Mapping {
        new: Some("out/{path}".into()),
        reference: Some("refs/{path}".into()),
        complete: true,
        ..Default::default()
    };
    vec![m.compile().unwrap()]
}

/// A manifest as `visualci verify` writes it, each named image changed, its new copy in `files/<n>/1-new.png`.
fn manifest(names: &[&str], passed: bool) -> Vec<u8> {
    let snapshots: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            json!({ "name": format!("refs/{n}"), "kind": "image", "state": "changed", "mapping": 0,
                    "reference": format!("refs/{n}.png"), "source": format!("out/{n}.png"),
                    "pages": [{ "page": 1, "state": "changed", "new_file": format!("files/{:04}/1-new.png", i + 1) }] })
        })
        .collect();
    serde_json::to_vec(&json!({ "version": 1, "passed": passed, "snapshots": snapshots })).unwrap()
}

/// A shard's results folder as a zip: its manifest, each snapshot's new copy holding `bytes`, and files nobody
/// named that a fetch must leave behind.
fn shard(names: &[&str], bytes: &[&[u8]], passed: bool) -> Vec<u8> {
    let m = manifest(names, passed);
    let paths: Vec<String> = (1..=names.len()).map(|i| format!("files/{i:04}/1-new.png")).collect();
    let mut files: Vec<(&str, &[u8])> =
        vec![("manifest.json", &m), ("files/0001/extra.html", b"<script>"), ("cache/page-1.png", b"planted")];
    files.extend(paths.iter().map(String::as_str).zip(bytes.iter().copied()));
    zip_of(&files)
}

fn fetched(label: &str) -> Fetched {
    Fetched {
        run: "r".into(),
        commit: "c".into(),
        artifacts: vec![label.into()],
        event: None,
        branch: None,
        fork: false,
        trusted: true,
    }
}

fn client() -> reqwest::blocking::Client {
    no_redirects().unwrap()
}

fn extract(bytes: Vec<u8>, limits: Limits) -> (tempfile::TempDir, Result<usize>) {
    let dir = tempfile::tempdir().unwrap();
    let mut budget = Budget::new(limits);
    let result = extract_zip(std::io::Cursor::new(bytes), dir.path(), &mut budget);
    (dir, result)
}

#[test]
fn relative_paths_stay_inside() {
    assert_eq!(relative("a/b.png").unwrap(), PathBuf::from("a").join("b.png"));
    for bad in ["", "/etc/passwd", "../x", "a/../../x", "a/./b", "a//b", "a\\..\\b", "C:/x", "c:x", "a/\u{0}b", "."] {
        assert!(relative(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_zip_writes_plain_files_and_folders() {
    let (dir, n) = extract(zip_of(&[("manifest.json", b"{}"), ("a/b/c.png", b"png")]), Limits::DEFAULT);
    assert_eq!(n.unwrap(), 2);
    assert_eq!(std::fs::read(dir.path().join("a/b/c.png")).unwrap(), b"png");
}

#[test]
fn a_zip_that_escapes_is_refused() {
    for name in ["../evil.png", "/abs.png", "a/../../evil.png", "a\\..\\..\\evil.png"] {
        let (dir, n) = extract(zip_of(&[(name, b"x")]), Limits::DEFAULT);
        assert!(n.is_err(), "{name}");
        assert!(!dir.path().parent().unwrap().join("evil.png").exists());
    }
}

#[test]
fn a_zip_with_a_symbolic_link_is_refused() {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    zip.add_symlink("link.png", "/etc/passwd", SimpleFileOptions::default()).unwrap();
    zip.finish().unwrap();
    let (dir, n) = extract(out.into_inner(), Limits::DEFAULT);
    assert!(format!("{:#}", n.unwrap_err()).contains("symbolic link"));
    assert!(std::fs::symlink_metadata(dir.path().join("link.png")).is_err());
}

#[test]
fn a_name_that_is_a_file_and_a_folder_is_refused() {
    let (_dir, n) = extract(zip_of(&[("a", b"1"), ("a/b.png", b"2")]), Limits::DEFAULT);
    assert!(n.is_err());
    let (_dir, n) = extract(zip_of(&[("a/b.png", b"1"), ("a", b"2")]), Limits::DEFAULT);
    assert!(n.is_err());
}

#[test]
fn limits_count_what_is_written_not_what_the_headers_say() {
    let small = Limits { download: 1 << 20, file: 10, total: 15, files: 3 };
    let (_d, n) = extract(zip_of(&[("big.png", &[0; 11])]), small);
    assert!(format!("{:#}", n.unwrap_err()).contains("larger than 10 bytes"));
    let (_d, n) = extract(zip_of(&[("a.png", &[0; 8]), ("b.png", &[0; 8])]), small);
    assert!(format!("{:#}", n.unwrap_err()).contains("15 bytes in all"));
    let (_d, n) = extract(zip_of(&[("a", b""), ("b", b""), ("c", b""), ("d", b"")]), small);
    assert!(n.is_err());
    // A zip bomb: a megabyte of zeros, compressed to about a kilobyte.
    let mut out = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut out);
    zip.start_file("bomb.png", SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated))
        .unwrap();
    zip.write_all(&vec![0; 1 << 20]).unwrap();
    zip.finish().unwrap();
    let (dir, n) = extract(out.into_inner(), small);
    assert!(n.is_err());
    assert!(std::fs::metadata(dir.path().join("bomb.png")).map_or(0, |m| m.len()) <= 11);
}

#[test]
fn remotes_name_their_repository() {
    let repo = |h: &str, o: &str, n: &str| Some(Repo { host: h.into(), owner: o.into(), name: n.into() });
    assert_eq!(parse_remote("git@github.com:DocSpring/visualci.git"), repo("github.com", "DocSpring", "visualci"));
    assert_eq!(parse_remote("https://github.com/DocSpring/visualci"), repo("github.com", "DocSpring", "visualci"));
    assert_eq!(parse_remote("https://someone@GitHub.com/o/r.git/"), repo("github.com", "o", "r"));
    assert_eq!(parse_remote("ssh://git@ghe.example.com:22/o/r.git"), repo("ghe.example.com", "o", "r"));
    assert_eq!(parse_remote("https://github.com/o/../r"), None);
    assert_eq!(parse_remote("https://github.com/o/r?x=1"), None);
}

#[test]
fn run_links_name_their_run() {
    let Source::Github { repo, run } = source_of_url("https://github.com/o/r/actions/runs/42/job/7").unwrap() else {
        panic!()
    };
    assert_eq!((repo.owner.as_str(), repo.name.as_str(), run), ("o", "r", Some(42)));
    let circle = |u: &str| match source_of_url(u).unwrap() {
        Source::Circle { slug, target } => (slug, target),
        Source::Github { .. } => panic!(),
    };
    use circleci::Target;
    assert_eq!(circle("https://app.circleci.com/pipelines/github/o/r/12"), ("gh/o/r".into(), Target::Pipeline(12)));
    assert_eq!(
        circle("https://app.circleci.com/pipelines/github/o/r/12/workflows/ab-12"),
        ("gh/o/r".into(), Target::Workflow("ab-12".into()))
    );
    assert_eq!(
        circle("https://app.circleci.com/pipelines/gh/o/r/12/workflows/ab/jobs/99"),
        ("gh/o/r".into(), Target::Job(99))
    );
    assert!(source_of_url("https://app.circleci.com/pipelines/github/o/r/12/workflows/a%2F..%2Fb").is_err());
    assert!(source_of_url("https://example.com/x").is_err());
}

#[test]
fn tokens_come_from_the_environment_or_the_circleci_config() {
    let env = |vars: &'static [(&'static str, &'static str)]| {
        move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_string())
    };
    let no_gh = |_: &str| None;
    let gh = |h: &str| (h == "ghe.example.com").then(|| "from-gh".to_string());
    let token = |vars, host| github::token(&env(vars), host, &no_gh);
    assert_eq!(token(&[("GITHUB_TOKEN", " a "), ("GH_TOKEN", "b")], "github.com").as_deref(), Some("a"));
    assert_eq!(token(&[("GITHUB_TOKEN", ""), ("GH_TOKEN", "b")], "github.com").as_deref(), Some("b"));
    // An environment token never goes to a host the environment doesn't name (security review F04).
    assert_eq!(token(&[("GITHUB_TOKEN", "a")], "github.com.evil.example"), None);
    assert_eq!(token(&[("GITHUB_TOKEN", "a"), ("GH_HOST", "ghe.example.com")], "evil.example"), None);
    assert_eq!(
        token(
            &[("GITHUB_TOKEN", "a"), ("GH_ENTERPRISE_TOKEN", "e"), ("GH_HOST", "ghe.example.com")],
            "ghe.example.com"
        )
        .as_deref(),
        Some("e")
    );
    assert_eq!(
        token(&[("GITHUB_SERVER_URL", "https://ghe.example.com"), ("GITHUB_TOKEN", "a")], "ghe.example.com").as_deref(),
        Some("a")
    );
    // gh's own login for that very host.
    assert_eq!(github::token(&env(&[("GITHUB_TOKEN", "a")]), "ghe.example.com", &gh).as_deref(), Some("from-gh"));
    assert_eq!(github::api(&env(&[]), "github.com"), "https://api.github.com");
    assert_eq!(
        github::api(&env(&[("GITHUB_API_URL", "https://evil.example/")]), "ghe.example.com"),
        "https://ghe.example.com/api/v3"
    );
    let home = tempfile::tempdir().unwrap();
    assert_eq!(circleci::token(&env(&[("CIRCLECI_TOKEN", "c")]), Some(home.path())).as_deref(), Some("c"));
    assert_eq!(circleci::token(&env(&[]), Some(home.path())), None);
    std::fs::create_dir(home.path().join(".circleci")).unwrap();
    std::fs::write(home.path().join(".circleci/cli.yml"), "host: https://circleci.com\ntoken: \"cli\"\n").unwrap();
    assert_eq!(circleci::token(&env(&[]), Some(home.path())).as_deref(), Some("cli"));
}

/// A repository with a results folder from an earlier fetch.
fn checkout() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let results = dir.path().join(".visualci");
    std::fs::create_dir_all(&results).unwrap();
    std::fs::write(results.join("stale.png"), b"old").unwrap();
    std::fs::write(results.join(MANIFEST), manifest(&[], true)).unwrap();
    (dir, results)
}

fn github_routes(storage: &str) -> Vec<Route> {
    let runs = json!({ "workflow_runs": [
        { "id": 5, "html_url": "https://github.com/o/r/actions/runs/5", "status": "completed", "head_sha": "abc",
          "event": "push", "head_branch": "main", "head_repository": { "id": 1 }, "repository": { "id": 1 } },
        { "id": 9, "html_url": "https://github.com/o/r/actions/runs/9", "status": "completed", "head_sha": "abc",
          "event": "pull_request", "head_branch": "fix", "head_repository": { "id": 1 }, "repository": { "id": 1 } },
        { "id": 12, "html_url": "https://github.com/o/r/actions/runs/12", "status": "completed", "head_sha": "abc",
          "event": "pull_request", "head_branch": "fix", "head_repository": { "id": 2 }, "repository": { "id": 1 } },
    ]});
    let artifacts = json!({ "total_count": 3, "artifacts": [
        { "id": 1, "name": "visualci-results-b", "size_in_bytes": 10, "expired": false },
        { "id": 2, "name": "coverage", "size_in_bytes": 10, "expired": false },
        { "id": 3, "name": "visualci-results-a", "size_in_bytes": 10, "expired": false },
    ]});
    vec![
        route("/repos/o/r/actions/runs?head_sha=abc&per_page=100", 200, &[], serde_json::to_vec(&runs).unwrap()),
        route(
            "/repos/o/r/actions/runs/9/artifacts?per_page=100&page=1",
            200,
            &[],
            serde_json::to_vec(&artifacts).unwrap(),
        ),
        route("/repos/o/r/actions/artifacts/1/zip", 302, &[("location", format!("{storage}/blob/1").as_str())], vec![]),
        route("/repos/o/r/actions/artifacts/3/zip", 302, &[("location", format!("{storage}/blob/3").as_str())], vec![]),
    ]
}

/// `fetch` of the `fix` branch's newest run for commit abc from the stub GitHub at `api`, with the token `sekret`.
fn fetch_fix(api: &str, suite: Option<&str>) -> (tempfile::TempDir, PathBuf, Fetched, Manifest) {
    let gh = github::Github { api: api.into(), token: "sekret".into(), suite: suite.map(Into::into), http: client() };
    let repo = Repo { host: "github.com".into(), owner: "o".into(), name: "r".into() };
    let (dir, results) = checkout();
    let (fetched, merged) = fetch_into(dir.path(), &results, &mappings(), Limits::DEFAULT, |into, budget| {
        let run = gh.latest_run(&repo, "abc", Some("fix"))?;
        gh.fetch(&repo, &run, into, budget)
    })
    .unwrap();
    (dir, results, fetched, merged)
}

#[test]
fn a_suite_fetches_only_its_own_artifact() {
    assert!(is_results("visualci-results-pat", Some("pat")) && is_results("visualci-results", None));
    assert!(!is_results("visualci-results-pat2", Some("pat")) && !is_results("visualci-results-pat", Some("pa")));
    let (storage, storage_seen) = stub(vec![route("/blob/1", 200, &[], shard(&["b"], &[b"B"], true))]);
    let (api, _) = stub(github_routes(&storage));
    let (_dir, _results, fetched, merged) = fetch_fix(&api, Some("b"));
    assert_eq!(fetched.artifacts, ["visualci-results-b"]);
    assert_eq!(merged.snapshots.len(), 1);
    assert!(
        storage_seen.lock().unwrap().iter().all(|r| !r.target.contains("/blob/3")),
        "a's artifact isn't downloaded"
    );
}

#[test]
fn github_fetches_the_newest_runs_results_and_keeps_the_token_off_the_storage() {
    let (storage, storage_seen) = stub(vec![
        route("/blob/1", 200, &[], shard(&["b"], &[b"B"], true)),
        route("/blob/3", 200, &[], shard(&["a"], &[b"A"], false)),
    ]);
    let (api, api_seen) = stub(github_routes(&storage));
    let (_dir, results, fetched, merged) = fetch_fix(&api, None);
    assert_eq!(fetched.run, "https://github.com/o/r/actions/runs/9");
    assert_eq!(fetched.artifacts, ["visualci-results-a", "visualci-results-b"]);
    assert!(!merged.passed);
    assert_eq!(merged.snapshots.len(), 2);
    // Both shards numbered their snapshot 1: b's is now 2, its copy moved with it.
    assert_eq!(std::fs::read(results.join("files/0001/1-new.png")).unwrap(), b"A");
    assert_eq!(std::fs::read(results.join("files/0002/1-new.png")).unwrap(), b"B");
    assert_eq!(merged.snapshots[1].pages[0].new_file.as_deref(), Some("files/0002/1-new.png"));
    Manifest::read(&results, &mappings()).unwrap();
    // Only the named copies came (security review F12 and F10).
    assert!(!results.join("files/0001/extra.html").exists() && !results.join("files/0002/extra.html").exists());
    assert!(!results.join("cache").exists());
    assert!(!results.join("stale.png").exists(), "the old results are replaced");
    assert_eq!(
        (fetched.event.as_deref(), fetched.branch.as_deref(), fetched.fork),
        (Some("pull_request"), Some("fix"), false)
    );
    let written: Value = serde_json::from_str(&std::fs::read_to_string(results.join(FETCHED)).unwrap()).unwrap();
    assert_eq!(written["commit"], "abc");
    assert!(
        api_seen
            .lock()
            .unwrap()
            .iter()
            .all(|s| s.headers.get("authorization").map(String::as_str) == Some("Bearer sekret"))
    );
    let storage_seen = storage_seen.lock().unwrap();
    assert_eq!(storage_seen.len(), 2);
    assert!(storage_seen.iter().all(|s| !s.headers.contains_key("authorization")), "{storage_seen:?}");
    // Nothing left beside the results.
    let left: Vec<_> = std::fs::read_dir(results.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, [std::ffi::OsString::from(".visualci")]);
}

#[test]
fn a_bad_artifact_leaves_the_old_results_alone() {
    let (storage, _) = stub(vec![
        route("/blob/1", 200, &[], shard(&["b"], &[b"B"], true)),
        route("/blob/3", 200, &[], zip_of(&[("../../escape.png", b"x")])),
    ]);
    let (api, _) = stub(github_routes(&storage));
    let gh = github::Github { api, token: "t".into(), suite: None, http: client() };
    let repo = Repo { host: "github.com".into(), owner: "o".into(), name: "r".into() };
    let (dir, results) = checkout();
    let error = fetch_into(dir.path(), &results, &mappings(), Limits::DEFAULT, |into, budget| {
        let run = gh.latest_run(&repo, "abc", Some("fix"))?;
        gh.fetch(&repo, &run, into, budget)
    })
    .unwrap_err();
    assert!(format!("{error:#}").contains("outside the results"), "{error:#}");
    assert_eq!(std::fs::read(results.join("stale.png")).unwrap(), b"old");
    assert!(!dir.path().join("escape.png").exists());
}

#[test]
fn a_run_still_going_or_without_results_is_explained() {
    let (api, _) = stub(vec![
        route(
            "/repos/o/r/actions/runs/7",
            200,
            &[],
            serde_json::to_vec(&json!({ "id": 7, "html_url": "u7", "status": "in_progress", "head_sha": "abc" }))
                .unwrap(),
        ),
        route("/repos/o/r/actions/runs?head_sha=def&per_page=100", 200, &[], br#"{"workflow_runs":[]}"#.to_vec()),
    ]);
    let gh = github::Github { api, token: "t".into(), suite: None, http: client() };
    let repo = Repo { host: "github.com".into(), owner: "o".into(), name: "r".into() };
    let run = gh.run(&repo, 7).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let error = gh.fetch(&repo, &run, dir.path(), &mut Budget::new(Limits::DEFAULT)).unwrap_err();
    assert!(error.to_string().contains("still in progress"), "{error}");
    let error = gh.latest_run(&repo, "def", None).err().unwrap();
    assert!(error.to_string().contains("no run for def"), "{error}");
}

#[test]
fn a_results_folder_under_a_symbolic_link_is_refused() {
    #[cfg(unix)]
    {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), dir.path().join("ci")).unwrap();
        let results = dir.path().join("ci/results");
        let error = fetch_into(dir.path(), &results, &mappings(), Limits::DEFAULT, |_, _| unreachable!()).unwrap_err();
        assert!(error.to_string().contains("symbolic link"), "{error}");
    }
}

#[test]
fn a_documents_new_file_moves_with_its_shard() {
    let dir = tempfile::tempdir().unwrap();
    let mut shards = Vec::new();
    for (label, name) in [("one", "a"), ("two", "b")] {
        let folder = dir.path().join(label);
        std::fs::create_dir_all(folder.join("files/0001")).unwrap();
        let m = json!({ "version": 1, "passed": false, "snapshots": [{
            "name": format!("refs/{name}"), "kind": "pdf", "state": "changed", "mapping": 0,
            "reference": format!("refs/{name}.pdf"), "source": format!("out/{name}.pdf"), "result": "files/0001/new.pdf",
            "pages": [{ "page": 1, "state": "changed", "new_file": "files/0001/1-new.png" }] }] });
        std::fs::write(folder.join("manifest.json"), m.to_string()).unwrap();
        std::fs::write(folder.join("files/0001/new.pdf"), format!("%PDF {name}")).unwrap();
        std::fs::write(folder.join("files/0001/1-new.png"), name).unwrap();
        shards.push((label.to_string(), folder));
    }
    let into = dir.path().join("merged");
    std::fs::create_dir(&into).unwrap();
    let merged = merge::merge(&shards, &mappings(), &into).unwrap();
    assert_eq!(merged.snapshots[1].result.as_deref(), Some("files/0002/new.pdf"));
    assert_eq!(std::fs::read_to_string(into.join("files/0002/new.pdf")).unwrap(), "%PDF b");
}

#[test]
fn shards_with_the_same_snapshot_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut shards = Vec::new();
    // Letter case aside: one file on macOS and Windows
    for (label, name) in [("one", "a"), ("two", "A")] {
        let folder = dir.path().join(label);
        std::fs::create_dir(&folder).unwrap();
        extract_zip(std::io::Cursor::new(shard(&[name], &[b"A"], true)), &folder, &mut Budget::new(Limits::DEFAULT))
            .unwrap();
        shards.push((label.to_string(), folder));
    }
    let into = dir.path().join("merged");
    std::fs::create_dir(&into).unwrap();
    let error = merge::merge(&shards, &mappings(), &into).unwrap_err();
    assert!(error.to_string().contains("refs/A"), "{error}");
}

#[test]
fn circleci_sends_its_token_only_to_its_own_hosts() {
    let (elsewhere, elsewhere_seen) = stub(vec![route("/m.json", 200, &[], manifest(&[], true))]);
    let jobs = json!({ "items": [{ "job_number": 31 }, { "name": "approval" }], "next_page_token": null });
    let artifacts = json!({ "items": [
        { "path": "visualci-results/manifest.json", "node_index": 0, "url": "{base}/files/0/manifest.json" },
        { "path": "visualci-results/files/0001/1-new.png", "node_index": 0, "url": "{base}/files/0/x.png" },
        { "path": "visualci-results/manifest.json", "node_index": 1, "url": format!("{elsewhere}/m.json") },
        { "path": "logs/out.txt", "node_index": 0, "url": "{base}/files/logs" },
    ], "next_page_token": null });
    let (api, seen) = stub(vec![
        route(
            "/project/gh/o/r/pipeline?branch=feature%2Fx",
            200,
            &[],
            serde_json::to_vec(&json!({ "items": [
            { "id": "p-new", "number": 8, "vcs": { "revision": "other" } },
            { "id": "p-1", "number": 7, "trigger": { "type": "webhook" }, "vcs": { "revision": "abc",
              "branch": "feature/x", "origin_repository_url": "https://github.com/someone/r",
              "target_repository_url": "https://github.com/o/r" } },
        ], "next_page_token": "" }))
            .unwrap(),
        ),
        route(
            "/pipeline/p-1/workflow",
            200,
            &[],
            br#"{"items":[{"id":"w-1","name":"test","status":"failed"}]}"#.to_vec(),
        ),
        route("/workflow/w-1/job", 200, &[], serde_json::to_vec(&jobs).unwrap()),
        route("/project/gh/o/r/31/artifacts", 200, &[], serde_json::to_vec(&artifacts).unwrap()),
        route("/files/0/manifest.json", 200, &[], manifest(&["x"], false)),
        route("/files/0/x.png", 302, &[("location", "{base}/blob/x.png")], vec![]),
        route("/blob/x.png", 200, &[], b"X".to_vec()),
    ]);
    let circle = circleci::Circle {
        api: api.clone(),
        token: "ctok".into(),
        suite: None,
        token_hosts: vec!["127.0.0.1".into()],
        http: client(),
    };
    let (dir, results) = checkout();
    let target = circleci::Target::Commit { branch: "feature/x".into(), sha: "abc".into() };
    let (fetched, merged) = fetch_into(dir.path(), &results, &mappings(), Limits::DEFAULT, |into, budget| {
        circle.fetch("gh/o/r", &target, into, budget)
    })
    .unwrap();
    let about = (fetched.commit.as_str(), fetched.event.as_deref(), fetched.branch.as_deref());
    assert_eq!(about, ("abc", Some("webhook"), Some("feature/x")));
    assert!(fetched.fork && !fetched.trusted, "built from another repository");
    assert_eq!(merged.snapshots.len(), 1);
    assert_eq!(std::fs::read(results.join("files/0001/1-new.png")).unwrap(), b"X");
    let seen = seen.lock().unwrap();
    for s in seen.iter() {
        let token = s.headers.get("circle-token").map(String::as_str);
        // The redirect's target is fetched again by hand, without the token.
        let expected = if s.target == "/blob/x.png" { None } else { Some("ctok") };
        assert_eq!(token, expected, "{}", s.target);
    }
    // Another server (another origin, over http) gets no token.
    let elsewhere_seen = elsewhere_seen.lock().unwrap();
    assert_eq!(elsewhere_seen.len(), 1);
    assert!(!elsewhere_seen[0].headers.contains_key("circle-token"));
}

#[test]
fn circleci_waits_for_running_workflows() {
    let (api, _) = stub(vec![
        route("/project/gh/o/r/pipeline/7", 200, &[], br#"{"id":"p-1","number":7,"vcs":{"revision":"abc"}}"#.to_vec()),
        route(
            "/pipeline/p-1/workflow",
            200,
            &[],
            br#"{"items":[{"id":"w-1","name":"test","status":"running"}]}"#.to_vec(),
        ),
    ]);
    let circle =
        circleci::Circle { api, token: "t".into(), suite: None, token_hosts: vec!["127.0.0.1".into()], http: client() };
    let dir = tempfile::tempdir().unwrap();
    let error = circle
        .fetch("gh/o/r", &circleci::Target::Pipeline(7), dir.path(), &mut Budget::new(Limits::DEFAULT))
        .unwrap_err();
    assert!(error.to_string().contains("still running"), "{error}");
}

#[test]
fn a_run_link_to_another_host_gets_no_token() {
    // A server that logs every request: a link naming it must not reach it with GITHUB_TOKEN.
    let (base, seen) = stub(vec![]);
    let host = Url::parse(&base).unwrap().host_str().unwrap().to_string();
    let port = Url::parse(&base).unwrap().port().unwrap();
    let url = format!("https://{host}:{port}/o/r/actions/runs/1");
    let source = source_of_url(&url).unwrap();
    let vars = |k: &str| (k == "GITHUB_TOKEN").then(|| "sekret".to_string());
    let ctx = Ctx { env: &vars, gh_token: &|_| None, branch: None, suite: None };
    let dir = tempfile::tempdir().unwrap();
    let error = download(&source, None, &ctx, dir.path(), &mut Budget::new(Limits::DEFAULT)).unwrap_err();
    assert!(error.to_string().contains("only to github.com"), "{error}");
    assert!(seen.lock().unwrap().is_empty());
    assert!(source_of_url(&format!("http://{host}:{port}/o/r/actions/runs/1")).is_err(), "an http link");
}

#[test]
fn a_manifest_naming_paths_outside_or_missing_is_refused() {
    let good = || serde_json::from_slice::<Value>(&manifest(&["a"], false)).unwrap();
    let cases: Vec<(&str, Value, bool)> = vec![
        ("/snapshots/0/pages/0/new_file", json!("../x.png"), false),
        ("/snapshots/0/pages/0/new_file", json!("/etc/passwd"), false),
        ("/snapshots/0/pages/0/new_file", json!("files/0001/2-new.png"), false),
        // Windows reads a backslash as a folder: `files/0001/1-new.png\..\x.png` is `files/0001/x.png` there.
        ("/snapshots/0/pages/0/new_file", json!("files/0001/1-new.png\\..\\x.png"), false),
        ("/snapshots/0/reference", json!("../outside.png"), false),
        ("/snapshots/0/name", json!("../a"), false),
        ("/snapshots/0/pages/0/page", json!(1), true),
    ];
    for (pointer, value, ok) in cases {
        let mut m = good();
        *m.pointer_mut(pointer).unwrap() = value.clone();
        let text = serde_json::to_vec(&m).unwrap();
        let (dir, results) = checkout();
        let result = fetch_into(dir.path(), &results, &mappings(), Limits::DEFAULT, |into, budget| {
            std::fs::create_dir(into.join("0"))?;
            budget.write(&into.join("0"), "manifest.json", &mut text.as_slice())?;
            budget.write(&into.join("0"), "files/0001/1-new.png", &mut b"A".as_slice())?;
            Ok(fetched("one"))
        });
        assert_eq!(result.is_ok(), ok, "{pointer} = {value}: {:?}", result.err());
        if !ok {
            assert_eq!(std::fs::read(results.join("stale.png")).unwrap(), b"old");
        }
    }
    // A copy the manifest names that the artifact doesn't hold.
    let (dir, results) = checkout();
    let missing = fetch_into(dir.path(), &results, &mappings(), Limits::DEFAULT, |into, budget| {
        std::fs::create_dir(into.join("0"))?;
        budget.write(&into.join("0"), "manifest.json", &mut manifest(&["a"], false).as_slice())?;
        Ok(fetched("one"))
    });
    assert!(format!("{:#}", missing.unwrap_err()).contains("doesn't hold"));
}

#[test]
fn a_folder_that_isnt_a_results_folder_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let results = dir.path().join(".visualci");
    std::fs::create_dir_all(&results).unwrap();
    std::fs::write(results.join("notes.txt"), b"mine").unwrap();
    let error = fetch_into(dir.path(), &results, &mappings(), Limits::DEFAULT, |into, budget| {
        std::fs::create_dir(into.join("0"))?;
        budget.write(&into.join("0"), "manifest.json", &mut manifest(&[], true).as_slice())?;
        Ok(fetched("one"))
    })
    .unwrap_err();
    assert!(error.to_string().contains("isn't a results folder"), "{error}");
    assert_eq!(std::fs::read(results.join("notes.txt")).unwrap(), b"mine");
}

/// A run is its repository's own only when the provider says so: a GitHub run whose head repository is missing (a
/// fork since deleted), or a CircleCI pipeline missing either repository, may be a fork's. GitHub's word is by
/// repository id, so a renamed repository's runs stay its own; CircleCI's URLs are compared however they're written.
#[test]
fn a_run_is_trusted_only_when_the_provider_says_it_built_this_repository() {
    let run = |head: Value, repository: Value| -> github::Run {
        serde_json::from_value(json!({ "id": 1, "html_url": "u", "status": "completed", "head_sha": "abc",
                                       "head_repository": head, "repository": repository }))
        .unwrap()
    };
    assert!(run(json!({ "id": 7, "full_name": "o/old-name" }), json!({ "id": 7, "full_name": "o/r" })).trusted());
    assert!(!run(json!({ "id": 8, "full_name": "o/r" }), json!({ "id": 7, "full_name": "o/r" })).trusted(), "by id");
    assert!(!run(Value::Null, json!({ "id": 7 })).trusted(), "a deleted fork's head repository is null");
    assert!(!run(json!({ "id": 7 }), Value::Null).trusted());
    assert!(!run(json!({}), json!({})).trusted(), "no ids, no trust");
    let pipeline = |origin: Option<&str>, target: Option<&str>| {
        circleci::own_repository(
            &json!({ "vcs": { "origin_repository_url": origin, "target_repository_url": target } }),
        )
    };
    let ours = Some("https://github.com/o/r");
    assert!(pipeline(ours, ours));
    for same in
        ["git@github.com:O/R.git", "https://GitHub.com/o/r.git", "ssh://git@github.com/o/r", "https://github.com/o/r/"]
    {
        assert!(pipeline(Some(same), ours), "{same}");
    }
    assert!(!pipeline(Some("https://github.com/someone/r"), ours));
    assert!(!pipeline(Some("https://gitlab.com/o/r"), ours), "another host");
    assert!(!pipeline(None, ours), "a missing origin may be a fork's");
    assert!(!pipeline(Some(""), Some("")));
    assert!(!pipeline(None, None));
}
