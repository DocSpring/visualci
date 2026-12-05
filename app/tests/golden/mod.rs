//! The answers recorded from the Loco server's request tests, as the port's contract: the same request must answer the
//! same JSON once run-to-run noise (ids, slugs, tokens, times, signatures) is replaced by numbered placeholders. CI's
//! visual job sends these files to VisualCI as its `json/` snapshots.
//!
//! Times are numbered by distinct value, so two rows a test creates in separate statements (two memberships, say) can
//! share a placeholder in one run and not the next, when a second ticks over between them. Pin such rows to one fixed
//! time (`UPDATE ... SET created_at = '...'`) before the call whose answer shows them.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

/// Assert that `value` matches the golden file `tests/golden/<kind>/<test>/<name>.json`. With
/// `VISUALCI_GOLDEN_UPDATE=1`, write it instead (an answer changed on purpose; review the diff).
///
/// # Panics
/// When it doesn't, showing both.
pub fn check(kind: &str, test: &str, name: &str, value: &serde_json::Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(kind)
        .join(test)
        .join(format!("{name}.json"));
    // A deliberate change to an answer: `VISUALCI_GOLDEN_UPDATE=1` writes the new answer, to review in the diff.
    if std::env::var("VISUALCI_GOLDEN_UPDATE").is_ok_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().expect("a golden file's directory")).expect("making the directory");
        let text = serde_json::to_string_pretty(&normalize(value)).expect("JSON") + "\n";
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("writing {}: {e}", path.display()));
        return;
    }
    let golden: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("reading {}: {e}", path.display())),
    )
    .expect("a golden file is JSON");
    let got = normalize(value);
    assert!(
        got == golden,
        "{} differs from today's answer.\n--- today\n{}\n--- now\n{}",
        path.display(),
        serde_json::to_string_pretty(&golden).unwrap_or_default(),
        serde_json::to_string_pretty(&got).unwrap_or_default()
    );
}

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

fn normalize(value: &serde_json::Value) -> serde_json::Value {
    let mut seen: HashMap<(&'static str, String), usize> = HashMap::new();
    let mut counts: HashMap<&'static str, usize> = HashMap::new();
    // The blob store's address, as CI's: VISUALCI_APP_TEST_S3_ENDPOINT moves it to another port on a build box.
    let endpoint = app::testing::s3_endpoint();
    let mut fix = |s: &str| -> String {
        let mut out = s.replace(&endpoint, "http://127.0.0.1:59000");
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
    walk(value, &mut fix)
}

fn walk(value: &serde_json::Value, fix: &mut impl FnMut(&str) -> String) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => serde_json::Value::String(fix(s)),
        serde_json::Value::Array(items) => items.iter().map(|v| walk(v, fix)).collect(),
        // Keys in sorted order, as today's server (without serde_json's preserve_order) numbered its placeholders.
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            keys.into_iter().map(|k| (k.clone(), walk(&map[k], fix))).collect()
        }
        other => other.clone(),
    }
}
