use envschema::{Group, Settings, Variable};

/// Where uploads go.
#[derive(Settings, Clone)]
#[settings(title = "Storage")]
struct Storage {
    /// The bucket's endpoint.
    #[env("APP_S3_ENDPOINT", required, example = "http://127.0.0.1:9000")]
    endpoint: String,
    /// The region.
    #[env("APP_S3_REGION", default = "auto")]
    region: String,
    /// The secret key.
    #[env("APP_S3_SECRET", secret, required_in_production)]
    secret: Option<String>,
}

/// Limits.
#[derive(Settings, Clone)]
struct Limits {
    /// Most uploads a day.
    #[env("APP_DAILY_UPLOADS", default = 50_000)]
    daily: i64,
    /// Whether sign-ups are closed.
    #[env("APP_WAITLIST", required_in_production)]
    waitlist: Option<bool>,
    /// Hosts allowed besides the configured ones.
    #[env("APP_EXTRA_HOSTS", default = "")]
    extra_hosts: Vec<String>,
    /// The webhook's secret, always needed.
    #[env("APP_WEBHOOK_SECRET", secret, required)]
    webhook_secret: String,
}

#[derive(Settings, Clone)]
struct Config {
    #[settings(nested)]
    storage: Storage,
    #[settings(nested)]
    limits: Limits,
}

const FULL: [(&str, &str); 5] = [
    ("APP_S3_ENDPOINT", "http://127.0.0.1:9000"),
    ("APP_S3_SECRET", "s3-very-secret"),
    ("APP_WAITLIST", "yes"),
    ("APP_EXTRA_HOSTS", "a.test, b.test"),
    ("APP_WEBHOOK_SECRET", "whsec-very-secret"),
];

#[test]
fn settings_load_with_their_defaults() {
    let config = Config::load(&FULL, true).expect("valid");
    assert_eq!(config.storage.endpoint, "http://127.0.0.1:9000");
    assert_eq!(config.storage.region, "auto");
    assert_eq!(config.storage.secret.as_deref(), Some("s3-very-secret"));
    assert_eq!(config.limits.daily, 50_000);
    assert_eq!(config.limits.waitlist, Some(true));
    assert_eq!(config.limits.extra_hosts, ["a.test", "b.test"]);
}

#[test]
fn every_problem_is_listed_at_once() {
    let env = [("APP_DAILY_UPLOADS", "lots"), ("APP_WEBHOOK_SECRET", "")];
    let problems = Config::load(&env, false).expect_err("invalid").to_string();
    assert!(problems.contains("APP_S3_ENDPOINT is required, but isn't set"), "{problems}");
    assert!(problems.contains("APP_DAILY_UPLOADS is set to `lots`, which is invalid"), "{problems}");
    assert!(problems.contains("APP_WEBHOOK_SECRET is required, but isn't set"), "an empty value is unset: {problems}");
    assert!(!problems.contains("APP_WAITLIST"), "only production needs it: {problems}");
}

#[test]
fn production_needs_its_settings() {
    let env = [("APP_S3_ENDPOINT", "http://s3"), ("APP_WEBHOOK_SECRET", "x")];
    let problems = Config::load(&env, true).expect_err("production").to_string();
    assert!(problems.contains("APP_S3_SECRET is required in production, but isn't set"), "{problems}");
    assert!(problems.contains("APP_WAITLIST is required in production, but isn't set"), "{problems}");
    assert!(Config::load(&env, false).is_ok());
}

#[test]
fn an_invalid_secret_is_never_echoed() {
    #[derive(Settings)]
    struct Port {
        /// A secret number.
        #[env("APP_PIN", secret, default = 0)]
        pin: u16,
    }
    let problems = Port::load(&[("APP_PIN", "hunter2")], false).expect_err("invalid").to_string();
    assert!(!problems.contains("hunter2"), "{problems}");
}

#[test]
fn secrets_are_masked_in_debug_and_summaries() {
    let config = Config::load(&FULL, true).expect("valid");
    for shown in [format!("{config:?}"), format!("{config:#?}"), config.summary().to_string()] {
        assert!(!shown.contains("very-secret"), "{shown}");
        assert!(shown.contains("<redacted>"), "{shown}");
    }
    let summary = config.summary().to_string();
    assert!(summary.contains("APP_S3_REGION=auto"), "{summary}");
    assert!(summary.contains("APP_S3_SECRET=<redacted>"), "{summary}");
    assert!(format!("{:?}", config.storage).contains("http://127.0.0.1:9000"));
}

#[test]
fn unknown_variables_name_the_closest_known_one() {
    let schema = Config::schema().ignoring(&["APP_TOKEN"]);
    let names = ["APP_S3_REGOIN", "APP_S3_REGION", "APP_TOKEN", "PATH", "APP_WAITLSIT", "APP_WAITLSIT"];
    let unknown = schema.unknown("APP_", names);
    assert_eq!(unknown.len(), 2, "{unknown:?}");
    assert_eq!(unknown[0].name, "APP_S3_REGOIN");
    assert_eq!(unknown[0].closest, Some("APP_S3_REGION"));
    assert_eq!(unknown[1].closest, Some("APP_WAITLIST"));
    assert_eq!(unknown[1].to_string(), "APP_WAITLSIT is set, but nothing reads it (did you mean APP_WAITLIST?)");
}

#[test]
fn external_variables_are_known_and_documented() {
    let schema = Config::schema().with_group(Group::external(
        "Framework",
        "Read by the framework.",
        &[Variable::new("DATABASE_URL", "The database.").secret().required_in_production()],
    ));
    assert!(schema.unknown("", ["DATABASE_URL"]).is_empty());
    assert_eq!(schema.mistakes("APP_"), Vec::<String>::new());
    let missing = schema.missing_in_production(&[("APP_S3_ENDPOINT", "x")]);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].variable, "DATABASE_URL");
    assert!(schema.markdown().contains("## Framework"));
}

#[test]
fn schema_mistakes_are_found() {
    #[derive(Settings)]
    struct Wrong {
        /// No prefix.
        #[env("S3_BUCKET", default = "b")]
        bucket: String,
    }
    let schema = Wrong::schema().ignoring(&["S3_BUCKET"]);
    let mistakes = schema.mistakes("APP_");
    assert_eq!(mistakes.len(), 2, "{mistakes:?}");
}

#[test]
fn the_docs_come_from_the_schema() {
    let markdown = Config::schema().markdown();
    let expected = "\
## Storage

Where uploads go.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `APP_S3_ENDPOINT` | string |  | **Required.** The bucket's endpoint. Example: `http://127.0.0.1:9000`. |
| `APP_S3_REGION` | string | `auto` | The region. |
| `APP_S3_SECRET` | string |  | **Required in production.** Secret. The secret key. |

## Limits

Limits.

| Variable | Type | Default | Description |
| --- | --- | --- | --- |
| `APP_DAILY_UPLOADS` | integer | `50000` | Most uploads a day. |
| `APP_WAITLIST` | boolean |  | **Required in production.** Whether sign-ups are closed. |
| `APP_EXTRA_HOSTS` | comma-separated list | (empty) | Hosts allowed besides the configured ones. |
| `APP_WEBHOOK_SECRET` | string |  | **Required.** Secret. The webhook's secret, always needed. |
";
    assert_eq!(markdown, expected);

    let example = Config::schema().dotenv_example();
    assert!(example.contains("# Required. The bucket's endpoint. Example: http://127.0.0.1:9000.\nAPP_S3_ENDPOINT=http://127.0.0.1:9000\n"), "{example}");
    assert!(example.contains("# APP_S3_REGION=auto\n"), "{example}");
    assert!(example.contains("\nAPP_WAITLIST=\n"), "{example}");
}
