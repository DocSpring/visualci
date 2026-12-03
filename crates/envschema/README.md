# envschema

Typed settings from prefixed environment variables, described once. A struct with `#[derive(Settings)]` is the
schema: each field names its variable, and its doc comment, type, default, and whether it's required, required in
production or secret come with it. From that one description, envschema loads the settings, checks them, masks the
secrets, warns about variables nothing reads, and writes the reference docs.

MSRV: Rust 1.88 (edition 2024). No dependencies besides its derive macro, [`envschema-derive`](https://crates.io/crates/envschema-derive).

## The conventions

envschema is built around a handful of conventions for how an app reads its environment:

- **One prefix for everything the app owns.** Every setting the app defines starts with the same prefix, such as
  `MYAPP_`. Variables a framework or library reads (`DATABASE_URL`, `RUST_LOG`, `PORT`) keep their own names, but are
  described in the same schema as an external group, so the docs list everything one process needs in one place.
- **Every setting is described.** Each has a description (the field's doc comment, which the derive requires), a type,
  and a default, and is marked `required`, `required_in_production` or `secret` where that applies.
- **Every problem at once, at boot.** Loading doesn't stop at the first missing or invalid variable: the error lists
  all of them, so one deploy shows everything that's wrong.
- **Secrets stay out of logs.** The derived `Debug` and `Summary` (the line an app logs at boot) show `<redacted>` for
  secret settings, and an invalid secret's value isn't echoed in the error.
- **Unknown prefixed variables are warned about.** A variable with the app's prefix that nothing reads is usually a typo
  or a renamed setting. `Schema::unknown` finds each one and names the closest known variable:
  `MYAPP_DATABSE_POOL is set, but nothing reads it (did you mean MYAPP_DATABASE_POOL?)`.
- **The docs are generated, and CI keeps them in step.** `Schema::markdown` writes a reference table and
  `Schema::dotenv_example` writes a `.env.example`. A test compares them with the committed files and fails when the
  schema changed without them.

## Quick start

```toml
[dependencies]
envschema = "0.1"
```

```rust,no_run
use envschema::{ProcessEnv, Settings};

/// How the server listens.
#[derive(Settings)]
#[settings(title = "Server")]
struct Server {
    /// The port to listen on.
    #[env("MYAPP_PORT", default = 8080)]
    port: u16,
    /// Signs session cookies. At least 32 random bytes.
    #[env("MYAPP_SECRET_KEY", secret, required)]
    secret_key: String,
    /// Postmark's server token, for email. Without it, email is only logged.
    #[env("MYAPP_POSTMARK_TOKEN", secret, required_in_production)]
    postmark_token: Option<String>,
}

#[derive(Settings)]
struct Config {
    #[settings(nested)]
    server: Server,
}

fn main() {
    let production = std::env::var("MYAPP_ENV").is_ok_and(|env| env == "production");
    let config = match Config::load(&ProcessEnv, production) {
        Ok(config) => config,
        Err(problems) => {
            // the environment is invalid:
            //   - MYAPP_SECRET_KEY is required, but isn't set
            //   - MYAPP_PORT is set to `80a`, which is invalid: expected a whole number (...)
            eprintln!("{problems}");
            std::process::exit(1);
        }
    };
    // MYAPP_PORT=8080 MYAPP_SECRET_KEY=<redacted>
    println!("{}", config.summary());

    let names: Vec<String> = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()).collect();
    for unknown in Config::schema().unknown("MYAPP_", names.iter().map(String::as_str)) {
        eprintln!("warning: {unknown}");
    }
}
```

[`examples/std_env.rs`](https://github.com/DocSpring/visualci/blob/main/crates/envschema/examples/std_env.rs) is the
same program: `cargo run -p envschema --example std_env` in VisualCI's repository.

## Declaring settings

On a field:

| Attribute | Field type | Meaning |
| --- | --- | --- |
| `#[env("NAME")]` | `Option<T>` | Optional: `None` when unset. |
| `#[env("NAME", default = ...)]` | `T` | The default when unset: a string, number or boolean literal, parsed like the variable's value and shown as written in the docs. |
| `#[env("NAME", required)]` | `T` | Loading fails when it's unset. |
| `required_in_production` | `Option<T>` | Loading fails when it's unset and the loader is in production mode. |
| `secret` | any | Masked in `Debug`, `Summary` and error messages. |
| `example = "..."` | any | An example value for the docs and `.env.example`. |
| `#[settings(nested)]` | another `Settings` struct | Its settings are a group of their own. |

On the struct, `#[settings(title = "...")]` titles its group in the docs (the struct's name otherwise), and its doc
comment introduces the group. An empty value counts as unset.

The types that work out of the box are `String`, `bool` (`true`/`false`, `1`/`0`, `yes`/`no`, `on`/`off`), the
integers, `f64` and `Vec<T>` of any of them (comma-separated). Implement `Value` for your own types. The derive also
implements `Debug`, with secrets masked, so don't derive `Debug` as well.

## Reading from any source

Settings are read through the `Source` trait, not straight from `std::env`, so the same struct loads from the process
environment (`ProcessEnv`), a map, a closure over a framework's own environment, or pairs in a test. Tests don't need
to set process variables, which parallel tests can't do safely.

An env map, here read from the process once:

```rust
use std::collections::HashMap;
use envschema::Settings;

#[derive(Settings)]
struct Worker {
    /// Jobs run at once.
    #[env("MYAPP_WORKER_CONCURRENCY", default = 4)]
    concurrency: u32,
    /// Queues to work, in order.
    #[env("MYAPP_WORKER_QUEUES", default = "default,mail")]
    queues: Vec<String>,
}

let mut env: HashMap<String, String> = std::env::vars().collect();
env.insert("MYAPP_WORKER_CONCURRENCY".into(), "8".into());
let worker = Worker::load(&env, false).unwrap();
assert_eq!(worker.concurrency, 8);
assert_eq!(worker.queues, ["default", "mail"]);
```

A source of your own: a `.env` file's values under the process's, which win. Any `Fn(&str) -> Option<String>` is a
source too.

```rust
use std::collections::HashMap;
use envschema::{Settings, Source};

/// The process's environment first, then the `.env` file's values.
struct WithDotenv {
    file: HashMap<String, String>,
}

impl Source for WithDotenv {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().or_else(|| self.file.get(name).cloned())
    }
}

#[derive(Settings)]
struct Cache {
    /// The cache's Redis URL.
    #[env("MYAPP_ENVSCHEMA_EXAMPLE_REDIS_URL", required)]
    redis_url: String,
}

let file = HashMap::from([("MYAPP_ENVSCHEMA_EXAMPLE_REDIS_URL".to_string(), "redis://127.0.0.1".to_string())]);
let cache = Cache::load(&WithDotenv { file }, false).unwrap();
assert_eq!(cache.redis_url, "redis://127.0.0.1");

// A closure works as a source as well.
let source = |name: &str| (name == "MYAPP_ENVSCHEMA_EXAMPLE_REDIS_URL").then(|| "redis://cache".to_string());
assert_eq!(Cache::load(&source, false).unwrap().redis_url, "redis://cache");
```

## Every problem at once, and secrets masked

```rust
use envschema::Settings;

#[derive(Settings)]
struct Billing {
    /// Stripe's secret API key.
    #[env("MYAPP_STRIPE_KEY", secret, required)]
    stripe_key: String,
    /// Days a trial lasts.
    #[env("MYAPP_TRIAL_DAYS", default = 14)]
    trial_days: u32,
    /// The PIN for the admin console.
    #[env("MYAPP_ADMIN_PIN", secret, default = 0)]
    admin_pin: u32,
}

let env = [("MYAPP_TRIAL_DAYS", "two weeks"), ("MYAPP_ADMIN_PIN", "hunter2")];
let error = Billing::load(&env, false).unwrap_err().to_string();
assert!(error.contains("MYAPP_STRIPE_KEY is required, but isn't set"));
assert!(error.contains("MYAPP_TRIAL_DAYS is set to `two weeks`, which is invalid: expected a whole number"));
assert!(error.contains("MYAPP_ADMIN_PIN is set to a value, which is invalid"));
assert!(!error.contains("hunter2"));

let billing = Billing::load(&[("MYAPP_STRIPE_KEY", "sk_live_123")], false).unwrap();
assert!(!format!("{billing:?}").contains("sk_live_123"));
assert_eq!(billing.summary().to_string(), "MYAPP_STRIPE_KEY=<redacted> MYAPP_TRIAL_DAYS=14 MYAPP_ADMIN_PIN=<redacted>");
```

`load_reporting` returns the settings (with defaults standing in for anything missing or invalid) and the problems,
for an app that collects them while it sets up and reports them later at boot.

## Production, and the framework's variables

`required_in_production` settings are required only when the loader is in production mode, so development runs
without a mail token or a payment key, and production refuses to start without one. Variables the app doesn't read
itself go in an external group: they're documented, they're never reported as unknown, and `missing_in_production`
checks the ones production needs.

```rust
use envschema::{Group, Settings, Variable};

#[derive(Settings)]
struct Mail {
    /// Postmark's server token.
    #[env("MYAPP_POSTMARK_TOKEN", secret, required_in_production)]
    postmark_token: Option<String>,
}

const FRAMEWORK: &[Variable] = &[
    Variable::new("DATABASE_URL", "The database's URL.").secret().required_in_production(),
    Variable::new("PORT", "The port the server listens on.").kind("integer").default("3000"),
];

let schema = Mail::schema().with_group(Group::external(
    "Framework",
    "The framework reads these itself, under its own names.",
    FRAMEWORK,
));
assert!(schema.mistakes("MYAPP_").is_empty());

let env = [("PORT", "8080")];
assert!(Mail::load(&env, false).is_ok());

let (_, mut problems) = Mail::load_reporting(&env, true);
problems.extend(schema.missing_in_production(&env));
let problems: Vec<String> = problems.iter().map(ToString::to_string).collect();
assert_eq!(problems, [
    "MYAPP_POSTMARK_TOKEN is required in production, but isn't set",
    "DATABASE_URL is required in production, but isn't set",
]);
```

`Schema::mistakes` finds mistakes in the schema itself (a name described twice, an app setting without the prefix), and
is worth a unit test.

## Unknown variables

```rust
use envschema::Settings;

#[derive(Settings)]
struct Database {
    /// Connections in the pool.
    #[env("MYAPP_DATABASE_POOL", default = 10)]
    pool: u32,
}

// Other programs that share the prefix (a CLI's token) are ignored, and names without the prefix aren't checked.
let schema = Database::schema().ignoring(&["MYAPP_CLI_TOKEN"]);
let names = ["MYAPP_DATABSE_POOL", "MYAPP_CLI_TOKEN", "HOME"];
let unknown = schema.unknown("MYAPP_", names);
assert_eq!(unknown.len(), 1);
assert_eq!(unknown[0].closest, Some("MYAPP_DATABASE_POOL"));
assert_eq!(
    unknown[0].to_string(),
    "MYAPP_DATABSE_POOL is set, but nothing reads it (did you mean MYAPP_DATABASE_POOL?)",
);
```

At boot, pass the process's variable names (`std::env::vars_os()`) and log each one as a warning.

## Generated docs, kept in step by CI

```rust
use envschema::Settings;

/// How the server listens.
#[derive(Settings)]
#[settings(title = "Server")]
struct Server {
    /// The port to listen on.
    #[env("MYAPP_PORT", default = 8080)]
    port: u16,
    /// Signs session cookies.
    #[env("MYAPP_SECRET_KEY", secret, required, example = "change-me")]
    secret_key: String,
}

let markdown = Server::schema().markdown();
assert!(markdown.starts_with("## Server\n\nHow the server listens.\n\n| Variable | Type | Default | Description |"));
assert!(markdown.contains("| `MYAPP_PORT` | integer | `8080` | The port to listen on. |"));
assert!(markdown.contains("**Required.** Secret. Signs session cookies. Example: `change-me`."));

let dotenv = Server::schema().dotenv_example();
assert!(dotenv.contains("# The port to listen on.\n# MYAPP_PORT=8080\n"));
assert!(dotenv.contains("# Required. Secret. Signs session cookies. Example: change-me.\nMYAPP_SECRET_KEY=change-me\n"));
```

Required settings are written out to fill in; the rest are commented out with their defaults. To keep the committed
files in step, a test compares them with what the schema generates, and rewrites them when asked to:

```rust
use std::path::Path;

/// Fails when the committed docs differ from what `schema` generates. `MYAPP_UPDATE_DOCS=1` rewrites them instead.
fn assert_docs_match(schema: &envschema::Schema, root: &Path) {
    let files = [
        (root.join("docs/environment-variables.md"), format!("# Environment variables\n\n{}", schema.markdown())),
        (root.join(".env.example"), schema.dotenv_example()),
    ];
    let update = std::env::var("MYAPP_UPDATE_DOCS").is_ok_and(|v| v == "1");
    for (path, expected) in files {
        if update {
            std::fs::write(&path, &expected).unwrap();
        } else {
            let committed = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(committed == expected, "{} is out of date: run the tests with MYAPP_UPDATE_DOCS=1", path.display());
        }
    }
}
```

Call it from a test in the app: `assert_docs_match(&config::schema(), Path::new(env!("CARGO_MANIFEST_DIR")))`.

## Laravel Rust

[Laravel Rust](https://crates.io/crates/laravel-rust) reads `.env` into its own `Env`, which treats `null` and empty
values as unset and gives each test app its own variables. A closure over `Env::get` is the source, and each group goes
into the framework's config as a section of its own. This is the integration in VisualCI's server
([`app/src/config.rs`](https://github.com/DocSpring/visualci/blob/main/app/src/config.rs)), shortened to two groups.
It isn't compiled here, to keep the framework out of envschema's dependencies:

```rust,ignore
use envschema::{Group, Settings, Variable};

#[derive(Settings, Clone)]
pub struct Config {
    #[settings(nested)]
    pub storage: Storage,
    #[settings(nested)]
    pub mail: Mail,
}

/// Every variable the server reads: the app's settings, then the framework's under their own names.
pub fn schema() -> envschema::Schema {
    Config::schema().with_group(Group::external(
        "Laravel Rust",
        "The framework reads these itself, under its own names.",
        &[
            Variable::new("APP_KEY", "Encrypts cookies and sessions.").secret().required_in_production(),
            Variable::new("DATABASE_URL", "The database's URL.").secret(),
        ],
    ))
}

/// Problems found by `install`, kept for `check`.
struct Problems(Vec<envschema::Problem>);

/// `App::new().with_config(config::install)`: read every setting from Laravel's environment and set each group.
pub fn install(config: &mut laravel::config::Config, env: &laravel::config::Env) {
    let production = config.app.env.is_production();
    let source = |name: &str| env.get::<String>(name);
    let (settings, mut problems) = Config::load_reporting(&source, production);
    if production {
        problems.extend(schema().missing_in_production(&source));
    }
    config.set(Problems(problems)).set(settings.storage.clone()).set(settings.mail.clone()).set(settings);
}

/// At boot, first: refuse to start with every problem listed.
pub fn check(config: &laravel::config::Config) -> laravel::Result<()> {
    match config.get::<Problems>() {
        Some(Problems(problems)) if !problems.is_empty() => {
            Err(laravel::Error::msg(envschema::Problems(problems.clone()).to_string()))
        }
        _ => Ok(()),
    }
}

/// At boot, after `check`: log the settings, secrets masked, and warn about unknown `MYAPP_` variables.
pub fn report(config: &laravel::config::Config) {
    if let Some(settings) = config.get::<Config>() {
        tracing::info!(settings = %settings.summary(), "configuration");
    }
    let names: Vec<String> = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()).collect();
    for unknown in schema().unknown("MYAPP_", names.iter().map(String::as_str)) {
        tracing::warn!(variable = %unknown.name, "{unknown}");
    }
}
```

A handler then takes one group, as it would any section: `Section<Storage>`.

## Loco

[Loco](https://loco.rs) needs no adapter either. Load the struct with `ProcessEnv` in your app's `Hooks` (before
`boot`, or in `after_context`), stop with the problems if there are any, and keep it in the context's shared store for
handlers to read. Loco's YAML config (`config/<environment>.yaml`, which can itself read variables with `get_env`)
stays as it is: envschema covers the app's own settings next to it, not the framework's config file.

## When to use it, and when not

Use envschema when an app (a web service, a worker) is configured by environment variables, as in a container or on a
twelve-factor platform, and you want the settings documented, checked at boot and safe to log, from one place.

Look elsewhere when:

- **Your configuration lives in files**, or layers files, environment and command-line flags.
  [figment](https://crates.io/crates/figment) layers providers well, and [config](https://crates.io/crates/config)
  (config-rs) merges files and the environment; envschema reads only variables, one value per variable.
- **You want serde.** [envy](https://crates.io/crates/envy) deserializes the environment into any `Deserialize`
  struct, with `from_iter` for a source of your own. It's smaller and has no metadata at all: no descriptions,
  secrets, docs or unknown-variable check.
- **You want a typed derive with defaults and file templates.** [confique](https://crates.io/crates/confique) is the
  closest crate: a derive, env names per field, defaults, doc comments kept as metadata, and generated TOML, YAML and
  JSON5 templates. It reads `std::env::var` only (no other source, so no per-test variables), and has nothing for
  secrets, `required_in_production`, unknown variables, or Markdown and `.env` output. If you don't need those, use it.

None of those warns about unknown prefixed variables. envschema is small on purpose: settings are flat values parsed
from text (no nested maps or arrays of tables), the struct can't be generic, and `Value` covers the common types, with
your own types added by implementing it.

## Licence

Apache-2.0. envschema was written for [VisualCI](https://visualci.com)'s server, where it runs in production.
