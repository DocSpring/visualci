//! envschema with nothing but the process's environment: load the settings, stop with every problem at once, log the
//! settings with secrets masked, and warn about `MYAPP_` variables nothing reads.
//!
//! ```sh
//! cargo run -p envschema --example std_env
//! MYAPP_SECRET_KEY=s3cret MYAPP_PROT=80 cargo run -p envschema --example std_env
//! MYAPP_ENV=production MYAPP_SECRET_KEY=s3cret cargo run -p envschema --example std_env
//! ```
//!
//! The first stops because `MYAPP_SECRET_KEY` is required, the second warns about `MYAPP_PROT` (did you mean
//! `MYAPP_PORT`?), and the third stops because production needs `MYAPP_POSTMARK_TOKEN`.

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
}

/// Email.
#[derive(Settings)]
#[settings(title = "Email")]
struct Mail {
    /// Postmark's server token. Without it, email is only logged.
    #[env("MYAPP_POSTMARK_TOKEN", secret, required_in_production)]
    postmark_token: Option<String>,
    /// The From address.
    #[env("MYAPP_MAIL_FROM", default = "MyApp <hello@example.com>")]
    from: String,
}

#[derive(Settings)]
struct Config {
    #[settings(nested)]
    server: Server,
    #[settings(nested)]
    mail: Mail,
}

fn main() {
    let production = std::env::var("MYAPP_ENV").is_ok_and(|env| env == "production");
    let config = match Config::load(&ProcessEnv, production) {
        Ok(config) => config,
        Err(problems) => {
            eprintln!("{problems}");
            std::process::exit(1);
        }
    };
    println!("configuration: {}", config.summary());

    let names: Vec<String> = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()).collect();
    for unknown in Config::schema().unknown("MYAPP_", names.iter().map(String::as_str)) {
        eprintln!("warning: {unknown}");
    }

    let Config { server, mail } = config;
    println!("listening on port {}, sending email from {}", server.port, mail.from);
    if !production && mail.postmark_token.is_none() {
        println!("no MYAPP_POSTMARK_TOKEN: email is only logged");
    }
}
