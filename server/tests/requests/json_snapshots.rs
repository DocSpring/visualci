//! JSON snapshots for VisualCI's own CI: with `VISUALCI_JSON_SNAPSHOTS=<dir>` set, the request tests write what the
//! MCP tools and the REST API answered to `<dir>/<mcp|api>/<test>/<name>.json`, and CI sends them to VisualCI as
//! JSON snapshots. Normal runs write nothing. A name a test records again gets `-2`, `-3` and so on, so inserting a
//! step adds one snapshot instead of renaming every later one.
//!
//! Values that change every run are test noise, not product output, so they're replaced before writing with
//! placeholders numbered in order of first appearance in the file: UUIDs (`<uuid:1>`), the tests' random org slugs
//! (`<org:1>`), tokens (`<token:1>`), prefixed ids such as feedback's `fb_…` (`<id:1>`), timestamps (`<time:1>`) and
//! presigned URL signatures (`<presigned>`). Two fields holding the same id still show the same placeholder.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{LazyLock, Mutex},
};

use regex::Regex;

static COUNTERS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// The running test's name (libtest names each test's thread after it), without the module path.
fn test_name() -> String {
    let thread = std::thread::current();
    let full = thread.name().unwrap_or("unknown");
    full.rsplit("::").next().unwrap_or(full).to_string()
}

/// Record a response as `<kind>/<test>/<name>.json` (`<name>-2.json` the second time the test records that name), when
/// `VISUALCI_JSON_SNAPSHOTS` is set.
pub fn record(kind: &str, name: &str, value: &serde_json::Value) {
    let Ok(dir) = std::env::var("VISUALCI_JSON_SNAPSHOTS") else {
        return;
    };
    let test = test_name();
    let safe: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let n = {
        let mut guard = COUNTERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let counters = guard.get_or_insert_with(HashMap::new);
        let n = counters.entry(format!("{kind}/{test}/{safe}")).or_insert(0);
        *n += 1;
        *n
    };
    let file = if n == 1 { format!("{safe}.json") } else { format!("{safe}-{n}.json") };
    let path = PathBuf::from(dir).join(kind).join(&test).join(file);
    std::fs::create_dir_all(path.parent().expect("a file path has a parent")).expect("creating the snapshot folder");
    let mut json = serde_json::to_string_pretty(&normalize(value)).expect("JSON serializes");
    json.push('\n');
    std::fs::write(&path, json).expect("writing a JSON snapshot");
}

/// The run-to-run noise, in the order it's replaced (a presigned URL's date before the timestamps).
static NOISE: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    [
        ("presigned", r"X-Amz-[A-Za-z-]+=[^&\s\x22\\]*(&X-Amz-[A-Za-z-]+=[^&\s\x22\\]*)*"),
        ("token", r"\bvc[iu]_[A-Za-z0-9]+"),
        ("id", r"\b[a-z]{2,8}_[0-9a-f]{32}\b"),
        ("uuid", r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"),
        ("org", r"\borg-[0-9a-f]{8}\b"),
        ("time", r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:?\d{2})?"),
    ]
    .into_iter()
    .map(|(kind, re)| (kind, Regex::new(re).expect("a valid pattern")))
    .collect()
});

/// The value with run-to-run noise replaced by numbered placeholders (see the module docs).
fn normalize(value: &serde_json::Value) -> serde_json::Value {
    let mut seen: HashMap<(&'static str, String), usize> = HashMap::new();
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    let mut fix = |s: &str| -> String {
        let mut out = s.to_string();
        for &(kind, ref re) in NOISE.iter() {
            out = re
                .replace_all(&out, |caps: &regex::Captures| {
                    if kind == "presigned" {
                        return "<presigned>".to_string();
                    }
                    let n = *seen.entry((kind, caps[0].to_string())).or_insert_with(|| {
                        let c = counts.entry(kind).or_insert(0);
                        *c += 1;
                        *c
                    });
                    format!("<{kind}:{n}>")
                })
                .into_owned();
        }
        out
    };
    fn walk(v: &serde_json::Value, fix: &mut dyn FnMut(&str) -> String) -> serde_json::Value {
        match v {
            serde_json::Value::String(s) => serde_json::Value::String(fix(s)),
            serde_json::Value::Array(items) => items.iter().map(|i| walk(i, fix)).collect(),
            serde_json::Value::Object(map) => map.iter().map(|(k, v)| (fix(k), walk(v, fix))).collect(),
            other => other.clone(),
        }
    }
    walk(value, &mut fix)
}

#[test]
fn normalizes_run_to_run_noise() {
    let id = "0b9f3c1e-6d2a-4f7b-9c1d-2e3f4a5b6c7d";
    let value = serde_json::json!({
        "id": id,
        "again": format!("build {id}"),
        "other": "11111111-2222-4333-8444-555555555555",
        "org": "org-1a2b3c4d",
        "token": "vci_AbC123xyz",
        "feedback": "fb_153333602b0a4be3811ea91b92af7d93",
        "at": "2026-12-01T00:07:44.123+00:00",
        "url": "http://minio/blobs/x?X-Amz-Algorithm=AWS4&X-Amz-Date=20261201T000744Z&X-Amz-Signature=ab12",
    });
    assert_eq!(
        normalize(&value),
        serde_json::json!({
            "id": "<uuid:1>",
            "again": "build <uuid:1>",
            "other": "<uuid:2>",
            "org": "<org:1>",
            "token": "<token:1>",
            "feedback": "<id:1>",
            "at": "<time:1>",
            "url": "http://minio/blobs/x?<presigned>",
        })
    );
}
