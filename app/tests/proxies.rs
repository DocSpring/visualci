//! Behind the trusted proxies (`VISUALCI_TRUSTED_PROXIES`, Envoy's nodes in production), a request's address is the right-most
//! `X-Forwarded-For` entry that isn't a trusted proxy: the client Cloudflare appended, never an address the client
//! sent itself. The public gallery's rate limit keys on it, so rotating a forged first entry doesn't dodge the limit.
//! Its own test binary: the gallery's rate-limit counter is per process.

use laravel::testing::prelude::*;

/// The limit here: a few requests, so the test reaches it quickly (the suite's default is raised past any test).
const PER_MINUTE: u8 = 5;

fn limited() -> Application {
    app::testing::configure().with_env("VISUALCI_GALLERY_PER_MINUTE", PER_MINUTE.to_string()).create()
}

#[laravel::test(app = limited)]
async fn a_client_cant_choose_its_rate_limit_key_with_its_own_x_forwarded_for(app: Application) -> laravel::Result<()> {
    let client = "198.51.100.77";
    for n in 0..PER_MINUTE {
        // A forged first entry, different every time; the proxy appended the real client after it.
        let forwarded = format!("1.2.3.{n}, {client}");
        let response =
            app.get("/g/no-such-org/project.json").with_ip([10, 42, 0, 5]).header("x-forwarded-for", &forwarded).await;
        assert_ne!(response.status(), 429, "request {n} was limited early");
    }
    let limited = app
        .get("/g/no-such-org/project.json")
        .with_ip([10, 42, 0, 5])
        .header("x-forwarded-for", format!("9.9.9.9, {client}"))
        .await;
    limited.assert_status(429);
    // Another client behind the same proxy has its own limit.
    app.get("/g/no-such-org/project.json")
        .with_ip([10, 42, 0, 5])
        .header("x-forwarded-for", "1.2.3.4, 198.51.100.78")
        .await
        .assert_status(404);
    Ok(())
}
