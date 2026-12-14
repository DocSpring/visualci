//! Postmark's bounce webhook (`notify::bounces`): a bounced or complained address gets only security emails, three
//! transient bounces in a row pause optional ones for a week, the account page shows it with "Send again", and only
//! verified addresses are emailed at all (Postmark's weekly digest, 14 Dec 2026).

use app::models::User;
use app::notify::{self, Kind, To};
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

const SECRET: &str = "hook-secret";

fn postmark() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_POSTMARK_SERVER_TOKEN", "test-token")
        .with_env("VISUALCI_POSTMARK_WEBHOOK_SECRET", SECRET)
        .create()
}

async fn verified(name: &str, email: &str) -> laravel::Result<User> {
    app::testing::fixtures::user(name, email).await
}

fn auth(password: &str) -> String {
    use base64::Engine;
    format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("postmark:{password}")))
}

async fn hook(app: &Application, event: serde_json::Value) -> String {
    let r = app.post("/webhooks/postmark").header("authorization", auth(SECRET)).json(event).await;
    r.assert_ok();
    r.json()["result"].as_str().unwrap_or_default().to_string()
}

fn bounce(id: i64, kind: &str, email: &str) -> serde_json::Value {
    json!({ "RecordType": "Bounce", "ID": id, "Type": kind, "Email": email, "Inactive": kind == "HardBounce",
            "Description": format!("{kind} from the receiving server") })
}

/// The state and error of the newest email of this kind to this address.
async fn last(kind: &'static str, to: &str) -> (String, Option<String>) {
    let row =
        db::query!("SELECT state, last_error FROM emails WHERE kind = {kind} AND recipient = {to} ORDER BY id DESC")
            .select_one()
            .await
            .unwrap()
            .expect("an email");
    (row.try_get("state").unwrap(), row.try_get("last_error").unwrap())
}

fn token_created() -> Kind {
    Kind::TokenCreated { name: "CI".into(), project: None }
}

fn credits_low() -> Kind {
    Kind::CreditsLow {
        pool: false,
        percent: 80,
        left: 200_000,
        total: 1_000_000,
        renews: "1 January 2027".into(),
        next: "1 January 2027".into(),
    }
}

/// Only Postmark, with the URL's password, reaches the webhook; without a secret set it isn't there.
#[laravel::test(app = postmark)]
async fn the_bounce_webhook_needs_its_password(app: Application) -> laravel::Result<()> {
    let event = bounce(1, "HardBounce", "ada@example.com");
    app.post("/webhooks/postmark").json(event.clone()).await.assert_status(401);
    app.post("/webhooks/postmark").header("authorization", auth("wrong")).json(event.clone()).await.assert_status(401);
    app.post("/webhooks/postmark").header("authorization", "Bearer x").json(event.clone()).await.assert_status(401);
    assert_eq!(hook(&app, event).await, "stopped");
    Ok(())
}

#[laravel::test]
async fn without_a_secret_the_bounce_webhook_isnt_there(app: Application) -> laravel::Result<()> {
    let event = bounce(1, "HardBounce", "ada@example.com");
    app.post("/webhooks/postmark").header("authorization", auth("")).json(event).await.assert_status(404);
    Ok(())
}

/// A hard bounce or a spam complaint stops the address: a security email still goes, nothing else does, and the
/// email that wasn't sent says why without waiting in staff's failed list.
#[laravel::test(app = postmark)]
async fn a_bounced_address_gets_only_security_emails(app: Application) -> laravel::Result<()> {
    let (ada, bea) = (verified("Ada", "ada@example.com").await?, verified("Bea", "bea@example.com").await?);
    let _postmark = client::fake().with("api.postmarkapp.com/*", json!({ "MessageID": "x" }));
    assert_eq!(hook(&app, bounce(10, "HardBounce", "Ada@Example.com")).await, "stopped");
    let complaint =
        json!({ "RecordType": "SpamComplaint", "ID": 11, "Type": "SpamComplaint", "Email": "bea@example.com" });
    assert_eq!(hook(&app, complaint).await, "stopped");
    for u in [&ada, &bea] {
        notify::queue(&Kind::RemovedFromOrg, To::User(u.id), None, &format!("removed:{}", u.id)).await?;
        notify::queue(&token_created(), To::User(u.id), None, &format!("token:{}", u.id)).await?;
    }
    let (state, why) = last("removed_from_org", "ada@example.com").await;
    assert_eq!(state, "failed");
    assert!(why.as_deref().unwrap_or_default().contains("bounced"), "{why:?}");
    assert!(last("removed_from_org", "bea@example.com").await.1.unwrap_or_default().contains("complained"));
    assert_eq!(last("token_created", "ada@example.com").await.0, "sent");
    assert_eq!(last("token_created", "bea@example.com").await.0, "sent");
    let unresolved: i64 = db::query!("SELECT count(*) FROM emails WHERE state = 'failed' AND dismissed_at IS NULL")
        .scalar()
        .await?
        .unwrap();
    assert_eq!(unresolved, 0, "a held email isn't a failure for staff to retry");
    Ok(())
}

/// Three transient bounces in a row pause optional emails for a week (other emails still go); Postmark retrying one
/// doesn't count twice, and a delivery between them starts the count again.
#[laravel::test(app = postmark)]
async fn three_transient_bounces_in_a_row_pause_optional_emails(app: Application) -> laravel::Result<()> {
    let ada = verified("Ada", "ada@example.com").await?;
    let _postmark = client::fake().with("api.postmarkapp.com/*", json!({ "MessageID": "x" }));
    let delivered = json!({ "RecordType": "Delivery", "Recipient": "ada@example.com" });
    assert_eq!(hook(&app, bounce(1, "Transient", "ada@example.com")).await, "transient");
    assert_eq!(hook(&app, bounce(1, "Transient", "ada@example.com")).await, "transient");
    assert_eq!(hook(&app, bounce(2, "SoftBounce", "ada@example.com")).await, "transient");
    assert_eq!(hook(&app, delivered).await, "delivered");
    assert_eq!(hook(&app, bounce(3, "Transient", "ada@example.com")).await, "transient");
    assert_eq!(hook(&app, bounce(4, "DnsError", "ada@example.com")).await, "transient");
    assert_eq!(hook(&app, bounce(5, "Transient", "ada@example.com")).await, "paused");
    assert_eq!(hook(&app, bounce(6, "AutoResponder", "ada@example.com")).await, "ignored");

    notify::queue(&credits_low(), To::User(ada.id), None, "low:1").await?;
    notify::queue(&Kind::RemovedFromOrg, To::User(ada.id), None, "removed:1").await?;
    assert!(last("credits_low", "ada@example.com").await.1.unwrap_or_default().contains("paused"));
    assert_eq!(last("removed_from_org", "ada@example.com").await.0, "sent");

    // A week later the pause is over by itself
    db::query!("UPDATE mail_holds SET paused_until = now() - interval '1 minute'").update().await?;
    notify::queue(&credits_low(), To::User(ada.id), None, "low:2").await?;
    assert_eq!(last("credits_low", "ada@example.com").await.0, "sent");
    Ok(())
}

/// The account page names the address and what happened; "Send again" reactivates it at Postmark and clears it,
/// and when Postmark refuses, says why and keeps it.
#[laravel::test(app = postmark)]
async fn the_account_page_shows_a_bounce_and_sends_again(app: Application) -> laravel::Result<()> {
    let ada = verified("Ada", "ada@example.com").await?;
    app.get("/api/ui/me").acting_as(&ada).await.assert_ok().assert_json_path("mail_hold", json!(null));
    hook(&app, bounce(42, "HardBounce", "ada@example.com")).await;
    let me = app.get("/api/ui/me").acting_as(&ada).await;
    me.assert_ok()
        .assert_json_path("mail_hold.state", "bounced")
        .assert_json_path("mail_hold.address", "ada@example.com");
    assert!(me.json()["mail_hold"]["reason"].as_str().unwrap().contains("HardBounce"));

    let send_again =
        || app.post("/api/ui/me/mail-hold/send-again").acting_as(&ada).header("sec-fetch-site", "same-origin");
    let refused = client::fake().with(
        "api.postmarkapp.com/bounces/42/activate",
        client::response().status(422).json(json!({ "Message": "spam complaints can't be reactivated" })),
    );
    let r = send_again().json(json!({})).await;
    r.assert_status(422);
    assert!(r.text().contains("spam complaints can't be reactivated"), "{}", r.text());
    refused.assert_sent_count(1);
    app.get("/api/ui/me").acting_as(&ada).await.assert_json_path("mail_hold.state", "bounced");

    let activated = client::fake().with("api.postmarkapp.com/bounces/42/activate", json!({ "Message": "OK" }));
    send_again().json(json!({})).await.assert_ok();
    activated.assert_sent_count(1);
    app.get("/api/ui/me").acting_as(&ada).await.assert_json_path("mail_hold", json!(null));
    Ok(())
}

/// Only a verified address is emailed: an account with no trusted address has a placeholder that can't receive mail.
#[laravel::test(app = postmark)]
async fn only_verified_addresses_are_emailed(_app: Application) -> laravel::Result<()> {
    let ada = verified("Ada", "ada@example.com").await?;
    let placeholder = "7+cat@users.noreply.github.visualci.com";
    let cat = create!(User { pid: laravel::str::uuid7(), name: "Cat", email: placeholder, staff: false }).await?;
    let _postmark = client::fake().with("api.postmarkapp.com/*", json!({ "MessageID": "x" }));
    assert_eq!(notify::queue(&Kind::RemovedFromOrg, To::User(cat.id), None, "removed:cat").await?, 0);
    assert_eq!(notify::queue(&Kind::RemovedFromOrg, To::User(ada.id), None, "removed:ada").await?, 1);
    let org = app::testing::fixtures::organization("acme").await?;
    for u in [&ada, &cat] {
        app::testing::fixtures::member(&org, u, "admin").await?;
    }
    assert_eq!(notify::queue(&credits_low(), To::Admins(org.id), None, "low:org").await?, 1, "Ada only");
    Ok(())
}
