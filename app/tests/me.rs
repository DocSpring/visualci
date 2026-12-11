//! The person's own page: who they are, their organizations and invitations, their email choices, the billing email
//! (admins), and "How did you hear", which the team's sign-up email waits for.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn person(name: &str, email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

async fn org_with(user: &User, slug: &str, role: &str) -> laravel::Result<i64> {
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {slug}, 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let id = user.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {id}, {role}, 'created', now(), now())"
    )
    .insert()
    .await?;
    Ok(org)
}

#[laravel::test]
async fn me_shows_their_organizations_and_email_choices(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    org_with(&ada, "acme", "admin").await?;
    app.get("/api/ui/me")
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_json_path("user.name", "Ada")
        .assert_json_path("organizations.0.slug", "acme")
        .assert_json_path("organizations.0.role", "admin")
        .assert_json_path("organizations.0.slug", "acme")
        .assert_json_path("notifications.low_credits", true)
        .assert_json_path("notifications.review_waiting", true)
        .assert_json_path("heard_about_options.1.key", "ai_assistant")
        .assert_json_path("forges", json!([]));
    // Signed out, the React app (asking for JSON) gets a 401; a page would go to /login
    app.get("/api/ui/me").header("accept", "application/json").await.assert_status(401);

    app.patch("/api/ui/me/notifications")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "receipts": false }))
        .await
        .assert_ok()
        .assert_json_path("receipts", false)
        .assert_json_path("low_credits", true)
        .assert_json_path("review_waiting", true);
    // Review reminders have their own switch
    app.patch("/api/ui/me/notifications")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "review_waiting": false }))
        .await
        .assert_ok()
        .assert_json_path("review_waiting", false)
        .assert_json_path("receipts", false);
    Ok(())
}

#[laravel::test]
async fn only_admins_set_the_billing_email(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let bob = person("Bob", "bob@example.com").await?;
    let org = org_with(&ada, "acme", "admin").await?;
    let bob_id = bob.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {bob_id}, 'member', 'invite', now(), now())"
    )
    .insert()
    .await?;
    let put = |who: &User, email: &str| {
        app.put("/api/ui/orgs/acme/billing-email")
            .acting_as(who)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "billing_email": email }))
    };
    put(&bob, "ap@example.com").await.assert_status(403);
    // Staff who aren't in it are nobody here.
    let sam = create!(User { pid: laravel::str::uuid7(), name: "Sam", email: "sam@example.com", staff: true }).await?;
    put(&sam, "ap@example.com").await.assert_status(404);
    put(&ada, "not an address").await.assert_status(422);
    put(&ada, " AP@Example.com ").await.assert_ok().assert_json_path("billing_email", "ap@example.com");
    put(&ada, "").await.assert_ok().assert_json_path("billing_email", json!(null));
    Ok(())
}

#[laravel::test]
async fn the_team_hears_about_a_sign_up_once_it_is_answered(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let id = ada.id;
    db::query!("UPDATE users SET heard_about_pending = true WHERE id = {id}").update().await?;
    app::auth::me::NotifySignups.dispatch().await?;
    let queued = || async {
        db::query!("SELECT count(*) FROM emails WHERE kind = 'new_signup' AND recipient = 'support@visualci.com'")
            .scalar::<i64>()
            .await
    };
    assert_eq!(queued().await?, Some(0), "it waits for the answer");

    app.post("/api/ui/me/heard-about")
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "source": "ai_assistant", "detail": "Claude" }))
        .await
        .assert_ok();
    assert_eq!(queued().await?, Some(1));
    let data: Option<String> = db::query!("SELECT data::text FROM emails WHERE kind = 'new_signup'").scalar().await?;
    let data = data.unwrap();
    assert!(data.contains("AI assistant: Claude") && data.contains("ada@example.com"), "{data}");
    app.get("/api/ui/me").acting_as(&ada).await.assert_json_path("heard_about_pending", false);

    // Once only.
    app::auth::me::NotifySignups.dispatch().await?;
    assert_eq!(queued().await?, Some(1));
    Ok(())
}

/// How many queries a signed-in request made, from its `Server-Timing` (`db;desc="N queries"`).
fn queries(timing: &str) -> u32 {
    timing.split("desc=\"").nth(1).and_then(|s| s.split(' ').next()).and_then(|n| n.parse().ok()).unwrap()
}

#[laravel::test]
async fn me_reads_the_same_whatever_the_number_of_organizations(app: Application) -> laravel::Result<()> {
    // The session lottery is off (app::configure), and stays off here even if it comes back: a winning draw deletes
    // expired sessions as the session saves, one more query on a random request.
    laravel::lottery::Lottery::always_lose();
    let ada = person("Ada", "ada@example.com").await?;
    org_with(&ada, "acme", "admin").await?;
    let count = |r: &laravel::testing::TestResponse| queries(r.header("server-timing").unwrap_or_default());
    let one = app.get("/api/ui/me").acting_as(&ada).await;
    one.assert_ok().assert_json_path("organizations.0.plan.name", "Free");
    for i in 0..5 {
        org_with(&ada, &format!("org-{i}"), "member").await?;
    }
    let six = app.get("/api/ui/me").acting_as(&ada).await;
    six.assert_ok().assert_json_path("organizations.5.plan.name", "Free");
    // Each organization's credits were several queries apiece, on every page load (sc-11292)
    assert_eq!(count(&six), count(&one), "/api/ui/me's queries grew with the person's organizations");
    Ok(())
}

#[laravel::test]
async fn the_apps_reads_say_where_their_time_went(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    org_with(&ada, "acme", "admin").await?;
    let response = app.get("/api/ui/me").acting_as(&ada).await;
    response.assert_ok();
    let timing = response.header("server-timing").unwrap_or_default().to_string();
    assert!(timing.starts_with("app;dur="), "{timing}");
    assert!(queries(&timing) > 0, "the session and the person's own rows are queries: {timing}");
    assert!(timing.contains(", pool;dur=") && timing.ends_with("github;desc=\"0 calls\""), "{timing}");
    Ok(())
}
