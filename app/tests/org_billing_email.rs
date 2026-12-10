//! Who may change an organization's billing email and new projects' settings over MCP and the API: its admins only.
//! Everyone else (a member, read access, a project token, an admin of another organization) is refused and changes
//! nothing. A change emails the admins and the old and new billing addresses, so a stolen admin token can't move
//! invoices quietly.

use app::models::User;
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use crate::org_settings::token;

async fn person(name: &str) -> laravel::Result<User> {
    crate::org_settings::person(name, &format!("{}@example.com", name.to_lowercase())).await
}

/// The row's settings, to show a refusal changed none of them.
async fn row(org: i64) -> laravel::Result<String> {
    let r = db::query!(
        "SELECT name, slug, billing_email, project_threshold::text AS t, project_comment_when_unchanged::text AS c \
         FROM organizations WHERE id = {org}"
    )
    .select_one()
    .await?
    .expect("the organization");
    Ok(format!(
        "{:?} {:?} {:?} {:?} {:?}",
        r.try_get::<String>("name")?,
        r.try_get::<String>("slug")?,
        r.try_get::<Option<String>>("billing_email")?,
        r.try_get::<Option<String>>("t")?,
        r.try_get::<Option<String>>("c")?
    ))
}

/// `update_organization` over MCP: whether it was refused.
async fn mcp(app: &Application, token: &str, args: Value) -> (bool, Value) {
    let r = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "update_organization", "arguments": args } }))
        .header("accept", "application/json, text/event-stream")
        .await;
    r.assert_ok();
    let result = r.json()["result"].clone();
    (result["isError"].as_bool().unwrap_or(false), result)
}

/// Emails about the billing email change, by recipient.
async fn notices(org: i64) -> laravel::Result<Vec<String>> {
    let rows = db::query!(
        "SELECT recipient FROM emails WHERE kind = 'billing_email_changed' AND organization_id = {org} ORDER BY recipient"
    )
    .select()
    .await?;
    rows.iter().map(|r| r.try_get::<String>("recipient")).collect()
}

#[laravel::test]
async fn only_admins_change_the_billing_email_and_each_change_is_emailed(app: Application) -> laravel::Result<()> {
    let (ada, bob, rita, oscar) =
        (person("Ada").await?, person("Bob").await?, person("Rita").await?, person("Oscar").await?);
    let org = fixtures::organization("acme").await?;
    let theirs = fixtures::organization("theirs").await?;
    fixtures::member(&org, &ada, "admin").await?;
    fixtures::member(&org, &bob, "member").await?;
    fixtures::member(&org, &rita, "read").await?;
    fixtures::member(&theirs, &oscar, "admin").await?;
    let web = fixtures::project(&org, "web").await?;
    let ada_t = token("user_tokens", ada.id).await?;
    let refused = [
        ("a member", token("user_tokens", bob.id).await?, 403),
        ("read access", token("user_tokens", rita.id).await?, 403),
        ("a project token", token("project_tokens", web.id).await?, 403),
        ("an admin of another organization", token("user_tokens", oscar.id).await?, 404),
    ];
    let before = row(org.id).await?;
    let change = json!({ "name": "Hijacked", "billing_email": "thief@example.net", "project_threshold": 0.9,
        "project_default_diff_options": true, "project_comment_when_unchanged": true });

    for (who, t, status) in &refused {
        let mut args = change.clone();
        args["org"] = json!("acme");
        let (err, r) = mcp(&app, t, args).await;
        assert!(err, "MCP let {who} change it: {r}");
        assert_eq!(row(org.id).await?, before, "MCP: {who} changed the row");
        app.patch("/api/v1/organizations/acme")
            .header("authorization", format!("Bearer {t}"))
            .json(change.clone())
            .await
            .assert_status(*status);
        assert_eq!(row(org.id).await?, before, "API: {who} changed the row");
    }
    assert!(notices(org.id).await?.is_empty());

    // An admin sets it: the admins and the new address hear of it
    let (err, r) = mcp(&app, &ada_t, json!({ "org": "acme", "billing_email": "billing@acme.com" })).await;
    assert!(!err, "{r}");
    assert_eq!(notices(org.id).await?, ["ada@example.com", "billing@acme.com"]);
    // Setting the same address again sends nothing more
    mcp(&app, &ada_t, json!({ "org": "acme", "billing_email": "Billing@acme.com" })).await;
    assert_eq!(notices(org.id).await?.len(), 2);
    // Moving it tells the old address too
    app.patch("/api/v1/organizations/acme")
        .header("authorization", format!("Bearer {ada_t}"))
        .json(json!({ "billing_email": "accounts@acme.com" }))
        .await
        .assert_ok();
    let sent = notices(org.id).await?;
    assert_eq!(sent.len(), 5, "{sent:?}");
    assert!(
        sent.contains(&"accounts@acme.com".to_string())
            && sent.iter().filter(|e| *e == "billing@acme.com").count() == 2
    );
    let data: Value =
        db::query!("SELECT data FROM emails WHERE kind = 'billing_email_changed' AND recipient = 'accounts@acme.com'")
            .scalar()
            .await?
            .expect("the email");
    assert_eq!(data["BillingEmailChanged"]["by"], json!("Ada"), "{data}");
    assert_eq!(data["BillingEmailChanged"]["from"], json!("billing@acme.com"), "{data}");
    Ok(())
}
