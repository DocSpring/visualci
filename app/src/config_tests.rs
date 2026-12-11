use std::io::Write;
use std::sync::{Arc, Mutex};

use super::*;

#[test]
fn the_database_url_turns_the_statement_cache_off() {
    assert_eq!(without_statement_cache("postgres://a@db/app"), "postgres://a@db/app?statement-cache-capacity=0");
    assert_eq!(
        without_statement_cache("postgres://a@db/app?sslmode=require"),
        "postgres://a@db/app?sslmode=require&statement-cache-capacity=0"
    );
    assert_eq!(
        without_statement_cache("postgres://a@db/app?statement-cache-capacity=50"),
        "postgres://a@db/app?statement-cache-capacity=50"
    );
    assert_eq!(without_statement_cache(""), "");
}

#[test]
fn an_application_name_is_used_only_when_it_is_safe() {
    assert_eq!(application_name(" visualci-web ").as_deref(), Some("visualci-web"));
    assert_eq!(application_name("visualci_worker").as_deref(), Some("visualci_worker"));
    assert_eq!(application_name(""), None);
    assert_eq!(application_name("web'; DROP TABLE x; --"), None);
    assert_eq!(application_name(&"a".repeat(64)), None);
}

#[test]
fn the_schema_has_no_mistakes() {
    assert_eq!(schema().mistakes(PREFIX), Vec::<String>::new());
}

/// The CLI and the renderers share the prefix: a server setting may share a name with one of theirs only when it
/// means the same thing (`VISUALCI_API_URL` is the API's address to both; the renderer token and version are the
/// renderers' own values).
#[test]
fn no_setting_takes_another_programs_name() {
    let schema = schema();
    for name in OTHER_PROGRAMS {
        assert!(schema.variables().all(|v| v.name != *name), "{name} is another program's");
    }
}

#[test]
fn every_default_is_valid() {
    let (_, problems) = Config::load_reporting(&|_: &str| None, false);
    assert!(problems.iter().all(|p| !p.message.contains("default")), "{problems:?}");
}

/// The review reminders' cutoff is a time with its offset: anything else stops the app at boot.
#[test]
fn the_review_reminders_cutoff_must_be_an_rfc_3339_time() {
    let read = |value: &'static str| {
        let source = move |name: &str| (name == "VISUALCI_REVIEW_REMINDERS_SINCE").then(|| value.to_string());
        Config::load_reporting(&source, false)
    };
    let (settings, _) = read("2026-12-11T03:10:00Z");
    let since = settings.review_reminders.since.expect("set").0;
    assert_eq!(since.as_second(), 1_796_958_600);
    for invalid in ["2026-12-11", "2026-12-11 03:10", "yesterday"] {
        let (_, problems) = read(invalid);
        let problem = problems.iter().find(|p| p.variable == "VISUALCI_REVIEW_REMINDERS_SINCE");
        assert!(problem.is_some_and(|p| p.message.contains("RFC 3339")), "{invalid}: {problems:?}");
    }
    let (settings, _) = read("");
    assert_eq!(settings.review_reminders.since, None, "empty is unset");
}

/// A captured log, for asserting what was logged.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn captured(f: impl FnOnce()) -> String {
    let log = Captured::default();
    let writer = log.clone();
    let subscriber =
        tracing_subscriber::fmt().with_writer(move || writer.clone()).with_ansi(false).without_time().finish();
    tracing::subscriber::with_default(subscriber, f);
    String::from_utf8(log.0.lock().unwrap().clone()).unwrap()
}

#[test]
fn an_unknown_variable_is_warned_about_with_the_closest_known_one() {
    let names = ["VISUALCI_S3_BUKET", "VISUALCI_TOKEN", "VISUALCI_S3_BUCKET", "PATH", "S3_BUCKET"];
    let log = captured(|| {
        let unknown = warn_unknown(names.map(String::from));
        assert_eq!(unknown.len(), 1, "{unknown:?}");
    });
    assert!(log.contains("WARN"), "{log}");
    assert!(log.contains("VISUALCI_S3_BUKET is set, but nothing reads it (did you mean VISUALCI_S3_BUCKET?)"), "{log}");
    assert!(!log.contains("VISUALCI_TOKEN"), "the CLI's: {log}");
}

#[test]
fn secrets_are_masked_when_the_configuration_is_logged() {
    let env = [
        ("VISUALCI_S3_ENDPOINT", "http://127.0.0.1:59000"),
        ("VISUALCI_S3_BUCKET", "visualci-test"),
        ("VISUALCI_S3_ACCESS_KEY_ID", "key-id-not-for-logs"),
        ("VISUALCI_S3_SECRET_ACCESS_KEY", "s3-secret-not-for-logs"),
        ("VISUALCI_RENDERER_TOKEN", "renderer-secret-not-for-logs"),
        ("VISUALCI_RENDERER_VERSION", "7"),
        ("VISUALCI_STRIPE_SECRET_KEY", "sk_live_secret-not-for-logs"),
        ("VISUALCI_EMAILS_HEARTBEAT_TOKEN", "heartbeat-secret-not-for-logs"),
    ];
    let settings = Config::load(&env, false).expect("valid");
    let summary = settings.summary().to_string();
    let debug = format!("{settings:?}");
    let log = captured(|| tracing::info!(settings = %settings.summary(), "VisualCI configuration"));
    for shown in [&summary, &debug, &log] {
        assert!(!shown.contains("not-for-logs"), "{shown}");
    }
    assert!(summary.contains("VISUALCI_S3_BUCKET=visualci-test"), "{summary}");
    assert!(summary.contains("VISUALCI_RENDERER_TOKEN=<redacted>"), "{summary}");
    assert!(summary.contains("VISUALCI_RENDERER_VERSION=7"), "{summary}");
}

/// The docs page and `.env.example` are generated from the schema: CI fails when they differ.
#[test]
fn the_generated_docs_match_the_schema() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = [
        (root.join("../frontend/content/docs/self-hosting/environment-variables.md"), docs_page()),
        (root.join(".env.example"), dotenv_example()),
    ];
    let update = std::env::var("VISUALCI_GOLDEN_UPDATE").is_ok_and(|v| v == "1");
    for (path, expected) in files {
        if update {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &expected).unwrap();
            continue;
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            committed == expected,
            "{} differs from app/src/config.rs's settings: run app/'s tests with VISUALCI_GOLDEN_UPDATE=1 and \
             commit it",
            path.display()
        );
    }
}
