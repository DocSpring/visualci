//! Invitations wait for their invitee to accept; only admins invite and manage members; an organization keeps an
//! admin; the forge's memberships stay the forge's; invitation emails are limited per day.

use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn person(name: &str, email: &str) -> laravel::Result<User> {
    let user = create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await?;
    let id = user.id;
    db::query!("UPDATE users SET email_verified_at = now() WHERE id = {id}").update().await?;
    User::find_or_fail(id).await
}

async fn org(slug: &str) -> laravel::Result<i64> {
    Ok(db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {slug}, 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .unwrap())
}

async fn join(org: i64, user: &User, role: &str, source: &str) -> laravel::Result<()> {
    let id = user.id;
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, created_at, updated_at) \
         VALUES ({org}, {id}, {role}, {source}, now(), now())"
    )
    .insert()
    .await?;
    Ok(())
}

async fn role_of(org: i64, user: &User) -> laravel::Result<Option<String>> {
    let id = user.id;
    db::query!("SELECT role FROM memberships WHERE organization_id = {org} AND user_id = {id}").scalar().await
}

#[laravel::test]
async fn an_invitation_waits_for_its_invitee_to_accept(app: Application) -> laravel::Result<()> {
    let acme = org("acme").await?;
    let admin = person("Grace", "grace@example.com").await?;
    let ada = person("Ada", "ada@example.com").await?;
    join(acme, &admin, "admin", "created").await?;

    let sent = app
        .post("/api/ui/orgs/acme/invitations")
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "invitee": "Ada@Example.com", "role": "member" }))
        .await;
    sent.assert_ok().assert_json_path("invitee", "ada@example.com").assert_json_path("role", "member");
    let id = sent.json()["id"].as_str().unwrap().to_string();
    assert_eq!(role_of(acme, &ada).await?, None, "nobody joins without saying so");
    let emails: Option<i64> =
        db::query!("SELECT count(*) FROM emails WHERE kind = 'invited' AND recipient = 'ada@example.com'")
            .scalar()
            .await?;
    assert_eq!(emails, Some(1));

    app.get("/api/ui/orgs/acme/members")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_json_path("invitations.0.id", id.as_str());
    app.get("/api/ui/invitations")
        .acting_as(&ada)
        .await
        .assert_ok()
        .assert_json_path("invitations.0.organization.slug", "acme")
        .assert_json_path("invitations.0.invited_by", "Grace");

    // Someone else can't take it.
    let eve = person("Eve", "eve@example.com").await?;
    app.post(format!("/api/ui/invitations/{id}/accept"))
        .acting_as(&eve)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_status(404);

    app.post(format!("/api/ui/invitations/{id}/accept"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_ok()
        .assert_json_path("slug", "acme");
    assert_eq!(role_of(acme, &ada).await?.as_deref(), Some("member"));
    let added: Option<i64> =
        db::query!("SELECT count(*) FROM emails WHERE kind = 'added_to_org' AND recipient = 'ada@example.com'")
            .scalar()
            .await?;
    assert_eq!(added, Some(1), "she's told she joined");
    // A second click finds nothing to accept.
    app.post(format!("/api/ui/invitations/{id}/accept"))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_status(404);
    app.get("/api/ui/invitations").acting_as(&ada).await.assert_json_path("invitations", json!([]));
    let members = app.get("/api/ui/orgs/acme/members").acting_as(&ada).await;
    members.assert_ok().assert_json_path("members.0.name", "Grace").assert_json_path("members.1.name", "Ada");
    assert!(members.json()["members"][0]["email"].is_null(), "a member doesn't see emails");
    Ok(())
}

#[laravel::test]
async fn only_admins_invite_and_an_invitation_never_lowers_a_role(app: Application) -> laravel::Result<()> {
    let acme = org("acme").await?;
    let admin = person("Grace", "grace@example.com").await?;
    let member = person("Ada", "ada@example.com").await?;
    let outsider = person("Eve", "eve@example.com").await?;
    join(acme, &admin, "admin", "created").await?;
    join(acme, &member, "member", "github").await?;
    for (who, status) in [(&member, 403), (&outsider, 404)] {
        app.post("/api/ui/orgs/acme/invitations")
            .acting_as(who)
            .header("sec-fetch-site", "same-origin")
            .json(json!({ "invitee": "someone@example.com", "role": "admin" }))
            .await
            .assert_status(status);
    }

    // By GitHub login, for someone who has signed in with it: it's recorded for their account.
    let ada_id = member.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1', 'ada-l', now(), now())"
    )
    .insert()
    .await?;
    let sent = app
        .post("/api/ui/orgs/acme/invitations")
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "invitee": "@Ada-L", "role": "read" }))
        .await;
    sent.assert_ok().assert_json_path("invitee", "@Ada-L (GitHub)");
    let id = sent.json()["id"].as_str().unwrap().to_string();
    app.post(format!("/api/ui/invitations/{id}/accept"))
        .acting_as(&member)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_ok();
    assert_eq!(role_of(acme, &member).await?.as_deref(), Some("member"));

    // Declining withdraws it.
    let again = app
        .post("/api/ui/orgs/acme/invitations")
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "invitee": "eve@example.com", "role": "member" }))
        .await;
    let id = again.json()["id"].as_str().unwrap().to_string();
    app.post(format!("/api/ui/invitations/{id}/decline"))
        .acting_as(&outsider)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_ok();
    app.get("/api/ui/orgs/acme/members").acting_as(&admin).await.assert_json_path("invitations", json!([]));
    Ok(())
}

#[laravel::test]
async fn admins_manage_members_and_the_organization_keeps_an_admin(app: Application) -> laravel::Result<()> {
    let acme = org("acme").await?;
    let admin = person("Grace", "grace@example.com").await?;
    let ada = person("Ada", "ada@example.com").await?;
    let forge = person("Linus", "linus@example.com").await?;
    join(acme, &admin, "admin", "created").await?;
    join(acme, &ada, "member", "invite").await?;
    join(acme, &forge, "member", "github").await?;

    app.patch(format!("/api/ui/orgs/acme/members/{}", admin.pid))
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "role": "member" }))
        .await
        .assert_status(422);
    app.patch(format!("/api/ui/orgs/acme/members/{}", forge.pid))
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "role": "read" }))
        .await
        .assert_status(422);
    app.patch(format!("/api/ui/orgs/acme/members/{}", ada.pid))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "role": "admin" }))
        .await
        .assert_status(403);
    app.patch(format!("/api/ui/orgs/acme/members/{}", ada.pid))
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "role": "admin" }))
        .await
        .assert_ok();
    assert_eq!(role_of(acme, &ada).await?.as_deref(), Some("admin"));

    // With another admin now, Grace can leave; then Ada is the last admin and can't.
    app.delete(format!("/api/ui/orgs/acme/members/{}", admin.pid))
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_ok();
    assert_eq!(role_of(acme, &admin).await?, None);
    app.delete(format!("/api/ui/orgs/acme/members/{}", ada.pid))
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .await
        .assert_status(422);
    let told: Option<i64> =
        db::query!("SELECT count(*) FROM emails WHERE recipient = 'grace@example.com'").scalar().await?;
    assert_eq!(told, Some(0), "someone removing themselves isn't emailed");
    Ok(())
}

#[laravel::test]
async fn invitation_emails_are_limited_per_recipient(app: Application) -> laravel::Result<()> {
    let acme = org("acme").await?;
    let admin = person("Grace", "grace@example.com").await?;
    join(acme, &admin, "admin", "created").await?;
    for n in 0..3 {
        let key = format!("old:{n}");
        db::query!(
            "INSERT INTO emails (kind, dedupe_key, recipient, data) VALUES ('invited', {key}, 'ada@example.com', '[]')"
        )
        .insert()
        .await?;
    }
    app.post("/api/ui/orgs/acme/invitations")
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "invitee": "ada@example.com", "role": "member" }))
        .await
        .assert_status(429);
    app.post("/api/ui/orgs/acme/invitations")
        .acting_as(&admin)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "invitee": "not an address", "role": "member" }))
        .await
        .assert_status(422);
    Ok(())
}

#[laravel::test]
async fn staff_are_no_admins_of_organizations_they_are_not_in(app: Application) -> laravel::Result<()> {
    let acme = org("acme").await?;
    let admin = person("Grace", "grace@example.com").await?;
    join(acme, &admin, "admin", "created").await?;
    let staff = person("Sam", "sam@example.com").await?;
    let staff_id = staff.id;
    db::query!("UPDATE users SET staff = true WHERE id = {staff_id}").update().await?;
    let staff = User::find_or_fail(staff_id).await?;
    app.get("/api/ui/orgs/acme/members").acting_as(&staff).await.assert_status(404);
    app.post("/api/ui/orgs/acme/invitations")
        .acting_as(&staff)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "invitee": "eve@example.com", "role": "admin" }))
        .await
        .assert_status(404);
    Ok(())
}
