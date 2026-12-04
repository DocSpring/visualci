//! Staff pages: the latest sign-ups and the waitlist, every email rendered, failed emails retried or dismissed; a 404
//! for anyone else.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn staff_see_sign_ups_and_emails_and_resolve_failures(app: Application) -> laravel::Result<()> {
    let grace =
        create!(User { pid: laravel::str::uuid7(), name: "Grace", email: "grace@example.com", staff: true }).await?;
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ada_id = ada.id;
    db::query!(
        "UPDATE users SET heard_about_source = 'ai_assistant', heard_about_detail = 'Claude' WHERE id = {ada_id}"
    )
    .update()
    .await?;
    for path in ["/api/ui/staff/signups", "/api/ui/staff/emails"] {
        app.get(path).acting_as(&ada).await.assert_status(404);
    }
    app.get("/api/ui/staff/signups")
        .acting_as(&grace)
        .await
        .assert_ok()
        .assert_json_path("signups.0.name", "Ada")
        .assert_json_path("signups.0.heard_about", "AI assistant: Claude");

    let failed: i64 = db::query!(
        "INSERT INTO emails (kind, dedupe_key, recipient, data, state, attempts, last_error) \
         VALUES ('welcome', 'w:1', 'ada@example.com', '[]', 'failed', 5, 'Postmark: HTTP 422') RETURNING id"
    )
    .scalar()
    .await?
    .unwrap();
    let page = app.get("/api/ui/staff/emails").acting_as(&grace).await;
    page.assert_ok().assert_json_path("failed.0.id", failed).assert_json_path("emails.0.kind", "credits_low");
    let resolve = |who: &User, action: &str| {
        app.post(format!("/api/ui/staff/emails/{failed}/resolve"))
            .acting_as(who)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "action": action }))
    };
    resolve(&ada, "dismiss").await.assert_status(404);
    resolve(&grace, "dismiss").await.assert_ok();
    resolve(&grace, "dismiss").await.assert_status(404);
    app.get("/api/ui/staff/emails").acting_as(&grace).await.assert_json_path("failed", json!([]));
    Ok(())
}

/// "What do you need from VisualCI?" becomes feedback of kind `request`, which staff read with the rest.
#[laravel::test]
async fn requests_reach_staffs_feedback_list(app: Application) -> laravel::Result<()> {
    let grace =
        create!(User { pid: laravel::str::uuid7(), name: "Grace", email: "grace@example.com", staff: true }).await?;
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let ask = |text: &str| {
        app.post("/api/ui/requests")
            .acting_as(&ada)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "text": text }))
    };
    ask("   ").await.assert_status(422);
    ask("Bitbucket support\nWe use Bitbucket Pipelines.")
        .await
        .assert_ok()
        .assert_json_path("email", "ada@example.com");

    app.get("/api/ui/staff/feedback").acting_as(&ada).await.assert_status(404);
    let list = app.get("/api/ui/staff/feedback").acting_as(&grace).await;
    list.assert_ok()
        .assert_json_path("feedback.0.kind", "request")
        .assert_json_path("feedback.0.title", "Bitbucket support")
        .assert_json_path("feedback.0.channel", "web")
        .assert_json_path("feedback.0.user.email", "ada@example.com");
    let id = list.json()["feedback"][0]["id"].as_i64().unwrap();
    app.get(format!("/api/ui/staff/feedback?before={id}"))
        .acting_as(&grace)
        .await
        .assert_ok()
        .assert_json_path("feedback", json!([]));
    Ok(())
}

/// The staff page's waitlist: how many are on it, how many have signed up since, and the latest entries.
#[laravel::test]
async fn staff_see_the_waitlist(app: Application) -> laravel::Result<()> {
    let grace =
        create!(User { pid: laravel::str::uuid7(), name: "Grace", email: "grace@example.com", staff: true }).await?;
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    db::query!(
        "INSERT INTO waitlist (forge, forge_user_id, login, name, email, source, created_at, updated_at) VALUES \
           ('github', '4001', 'ada-gh', 'Ada', 'ADA@example.com', 'web', now() - interval '2 days', now()), \
           ('github', '4002', 'kim-gh', 'Kim', 'kim@example.com', 'mcp: Cursor', now() - interval '1 day', now())"
    )
    .insert()
    .await?;
    app.get("/api/ui/staff/signups").acting_as(&ada).await.assert_status(404);
    app.get("/api/ui/staff/signups")
        .acting_as(&grace)
        .await
        .assert_ok()
        .assert_json_path("waitlist.total", 2)
        .assert_json_path("waitlist.signed_up_since", 1)
        .assert_json_path("waitlist.entries.0.login", "kim-gh")
        .assert_json_path("waitlist.entries.0.source", "mcp: Cursor")
        .assert_json_path("waitlist.entries.0.signed_up", false)
        .assert_json_path("waitlist.entries.1.login", "ada-gh")
        .assert_json_path("waitlist.entries.1.signed_up", true);
    Ok(())
}
