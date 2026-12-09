//! Organizations and projects through MCP: creating and updating them, renaming, inviting members, linking a
//! repository, deleting a project, and what each kind of token may do there.

use super::*;
use crate::github_key::app_key;

#[laravel::test]
async fn a_personal_token_manages_organizations_projects_and_tokens(app: Application) -> laravel::Result<()> {
    Box::pin(personal_token_manages(app)).await
}

async fn personal_token_manages(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_personal_token_manages_organizations_projects_and_tokens";
    let f = fixture().await?;
    let t = &f.user_token;

    let (err, me) = call(&app, TEST, t, "whoami", json!({})).await;
    assert!(!err);
    assert_eq!(me["kind"], "user");
    assert_eq!(me["organizations"][0]["projects"].as_array().unwrap().len(), 2);
    assert_eq!(me["via"], json!({ "source": "personal_token", "token_name": "agent" }), "{me}");

    let (err, org) = call(&app, TEST, t, "get_organization", json!({ "org": f.org })).await;
    assert!(!err, "{org}");
    assert_eq!(org["usage"]["plan"]["id"], "free");
    assert_eq!(org["usage"]["included_credits"], 25000);
    assert_eq!(org["usage"]["credits_this_month"], 0);

    let new_org = format!("{}-b", f.org);
    let (err, _) = call(&app, TEST, t, "create_organization", json!({ "slug": new_org, "name": "B" })).await;
    assert!(!err);
    let (err, p) =
        call(&app, TEST, t, "create_project", json!({ "org": new_org, "slug": "docs", "name": "Docs" })).await;
    assert!(!err, "{p}");
    let project = format!("{new_org}/docs");

    let (err, s) = call(&app, TEST, t, "update_project", json!({ "project": project, "dpi": 150 })).await;
    assert!(!err, "{s}");
    assert_eq!(s["settings"]["dpi"], 150);
    assert_eq!(s["settings"]["repository_url"], Value::Null);
    // Linking a repository needs the forge to agree; a URL VisualCI doesn't know is refused.
    let (err, s) = call(
        &app,
        TEST,
        t,
        "update_project",
        json!({ "project": project, "repository_url": "https://example.com/a/b" }),
    )
    .await;
    assert!(err && s.to_string().contains("isn't a repository URL"), "{s}");
    let (err, s) = call(&app, TEST, t, "update_project", json!({ "project": project, "dpi": 9000 })).await;
    assert!(err, "{s}");

    // Ignore rules for text snapshots: each scoped to a snapshot glob, checked when saved, blank lines dropped.
    let (err, s) = call(
        &app,
        TEST,
        t,
        "update_project",
        json!({ "project": project, "ignore_rules": [{ "snapshots": "api/**", "json_paths": ["$.generated_at", " "],
            "text_patterns": ["\\d{4}-\\d{2}-\\d{2}"] }] }),
    )
    .await;
    assert!(!err, "{s}");
    assert_eq!(s["settings"]["ignore_rules"][0]["snapshots"], "api/**");
    assert_eq!(s["settings"]["ignore_rules"][0]["json_paths"], json!(["$.generated_at"]));
    assert_eq!(s["settings"]["ignore_rules"][0]["text_patterns"], json!(["\\d{4}-\\d{2}-\\d{2}"]));
    for (rules, needle) in [
        (json!([{ "snapshots": "**", "json_paths": ["$.items["] }]), "JSON path"),
        (json!([{ "snapshots": "**", "text_patterns": ["("] }]), "pattern"),
        (json!([{ "snapshots": "", "json_paths": ["$.a"] }]), "names the snapshots"),
        (json!([{ "json_paths": ["$.a"] }]), "snapshots"),
    ] {
        let (err, s) =
            call(&app, TEST, t, "update_project", json!({ "project": project, "ignore_rules": rules })).await;
        assert!(err, "{s}");
        assert!(s.to_string().contains(needle), "{needle}: {s}");
    }

    let (err, token) =
        call(&app, TEST, t, "create_project_token", json!({ "project": project, "name": "CircleCI" })).await;
    assert!(!err, "{token}");
    assert!(token["token"].as_str().unwrap().starts_with("vci_"));
    let (_, got) = call(&app, TEST, t, "get_project", json!({ "project": project })).await;
    assert_eq!(got["tokens"].as_array().unwrap().len(), 1);
    let (err, _) =
        call(&app, TEST, t, "delete_project_token", json!({ "project": project, "token_id": token["id"] })).await;
    assert!(!err);

    // Someone else's organization stays invisible.
    let (err, _) = call(&app, TEST, t, "get_organization", json!({ "org": "nobody-else" })).await;
    assert!(err);
    Ok(())
}

#[laravel::test]
async fn projects_can_be_renamed(app: Application) -> laravel::Result<()> {
    const TEST: &str = "projects_can_be_renamed";
    let f = fixture().await?;
    let old = format!("{}/pdfs", f.org);
    let (err, s) =
        call(&app, TEST, &f.user_token, "update_project", json!({ "project": old, "slug": "monorepo" })).await;
    assert!(!err, "{s}");
    assert_eq!(s["settings"]["slug"], "monorepo");
    // The old reference is gone; the new one works.
    let (err, _) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": old })).await;
    assert!(err, "the old slug no longer finds the project");
    // Taken or invalid slugs are refused.
    let renamed = format!("{}/monorepo", f.org);
    let (err, got) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": renamed })).await;
    assert!(!err, "{got}");
    for (slug, needle) in [("shots", "already has"), ("Not OK", "lowercase")] {
        let (err, e) =
            call(&app, TEST, &f.user_token, "update_project", json!({ "project": renamed, "slug": slug })).await;
        assert!(err, "{e}");
        assert!(e.to_string().contains(needle), "{needle}: {e}");
    }
    Ok(())
}

/// A project token is CI's: it sends builds, reviews and comments, but can't mint tokens, change the project's settings
/// or see the organization's members, so a leaked CI secret can't keep itself alive or loosen the checks.
#[laravel::test]
async fn a_project_token_acts_as_a_member_not_an_admin(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_project_token_acts_as_a_member_not_an_admin";
    let f = fixture().await?;
    let t = &f.project_token;
    let (err, r) = call(&app, TEST, t, "create_project_token", json!({ "name": "spare" })).await;
    assert!(err, "no new tokens: {r}");
    let (err, r) = call(&app, TEST, t, "update_project", json!({ "ci_mode": "review" })).await;
    assert!(err, "no settings: {r}");
    let (err, org) = call(&app, TEST, t, "get_organization", json!({ "org": f.org })).await;
    assert!(!err, "{org}");
    assert_eq!(org["members"], json!([]), "no members' emails");
    assert_eq!(org["projects"].as_array().map(Vec::len), Some(1), "only its own project: {org}");
    let (_, orgs) = call(&app, TEST, t, "list_organizations", json!({})).await;
    assert_eq!(orgs["organizations"][0]["projects"], json!(["pdfs"]));
    // A person's token still can.
    let (err, r) = call(
        &app,
        TEST,
        &f.user_token,
        "create_project_token",
        json!({ "project": format!("{}/pdfs", f.org), "name": "spare" }),
    )
    .await;
    assert!(!err, "{r}");
    Ok(())
}

/// Only an organization's admins invite people, with a person's token, and a recipient is invited at most three times
/// a day. (New: today's server has no golden for invite_member.)
#[laravel::test]
async fn invite_member_checks_who_may_invite_and_its_limits(app: Application) -> laravel::Result<()> {
    Box::pin(invite_member_checks(app)).await
}

async fn invite_member_checks(app: Application) -> laravel::Result<()> {
    const TEST: &str = "invite_member_checks_who_may_invite_and_its_limits";
    let f = fixture().await?;
    let org = Organization::find_or_fail(f.organization_id).await?;
    let member =
        create!(User { pid: laravel::str::uuid7(), name: "member", email: "member@example.com", staff: false }).await?;
    app::testing::fixtures::member(&org, &member, "member").await?;
    // Both memberships at one fixed time, so the golden never depends on a second ticking over between them and the
    // invitation (`since` has seconds).
    let org_id = org.id;
    db::query!("UPDATE memberships SET created_at = '2026-11-20 15:00:00+00' WHERE organization_id = {org_id}")
        .update()
        .await?;
    let member_token = token("user_tokens", member.id, "member", "vcu").await?;
    let invite = json!({ "org": f.org, "invitee": "ada@example.com", "role": "member" });

    let (err, r) = call(&app, TEST, &f.project_token, "invite_member", invite.clone()).await;
    assert!(err && r.to_string().contains("personal access token"), "a project token can't invite: {r}");
    let (err, r) = call(&app, TEST, &member_token, "invite_member", invite.clone()).await;
    assert!(err && r.to_string().contains("only an organization's admins"), "a member can't: {r}");

    let (err, r) = call(&app, TEST, &f.user_token, "invite_member", invite.clone()).await;
    assert!(!err, "{r}");
    assert_eq!(r["invitation"]["invitee"], "ada@example.com", "{r}");
    assert_eq!(r["invitation"]["role"], "member");
    // Inviting the same person again keeps one invitation (and one email). Someone invited three times in a day (here by
    // other organizations) isn't invited again until tomorrow.
    let (err, r) = call(&app, TEST, &f.user_token, "invite_member", invite.clone()).await;
    assert!(!err, "{r}");
    for n in 0..3 {
        let key = format!("invited:elsewhere:{n}");
        db::query!(
            "INSERT INTO emails (kind, dedupe_key, recipient, data) VALUES ('invited', {key}, 'bea@example.com', '{{}}')"
        )
        .insert()
        .await?;
    }
    let bea = json!({ "org": f.org, "invitee": "bea@example.com", "role": "read" });
    let (err, r) = call(&app, TEST, &f.user_token, "invite_member", bea).await;
    assert!(err && r.to_string().contains("invited too often"), "{r}");
    Ok(())
}

/// A person's organizations, with their role, usage and projects. (New: today's tests read it with a project token
/// only.)
#[laravel::test]
async fn list_organizations_lists_a_persons_organizations(app: Application) -> laravel::Result<()> {
    const TEST: &str = "list_organizations_lists_a_persons_organizations";
    let f = fixture().await?;
    let (err, orgs) = call(&app, TEST, &f.user_token, "list_organizations", json!({})).await;
    assert!(!err, "{orgs}");
    assert_eq!(orgs["organizations"][0]["slug"], f.org);
    assert_eq!(orgs["organizations"][0]["role"], "admin");
    assert_eq!(orgs["organizations"][0]["projects"], json!(["pdfs", "shots"]));
    assert_eq!(orgs["organizations"][0]["usage"]["plan"]["id"], "free");
    Ok(())
}

/// A slug that's taken is refused in today's words. (New: today's server has no golden for it.)
#[laravel::test]
async fn create_organization_refuses_a_taken_slug(app: Application) -> laravel::Result<()> {
    const TEST: &str = "create_organization_refuses_a_taken_slug";
    let f = fixture().await?;
    let (err, r) =
        call(&app, TEST, &f.user_token, "create_organization", json!({ "slug": f.org, "name": "Again" })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!(format!("the slug {} is taken", f.org)));
    Ok(())
}

/// `update_organization` renames an organization with the settings page's rules: admins with a person's token, and the
/// old slug keeps working. (New: today's server has no such tool.)
#[laravel::test]
async fn admins_update_the_organization(app: Application) -> laravel::Result<()> {
    const TEST: &str = "admins_update_the_organization";
    let f = fixture().await?;
    let org = Organization::find_or_fail(f.organization_id).await?;
    let email = format!("{}@example.com", laravel::str::uuid7());
    let bob = create!(User { pid: laravel::str::uuid7(), name: "bob", email: email, staff: false }).await?;
    app::testing::fixtures::member(&org, &bob, "member").await?;
    // Both memberships at one fixed time, so the goldens never depend on a second ticking over between them (`since`
    // has seconds: main's CI failed on it at e0437f4).
    let org_id = org.id;
    db::query!("UPDATE memberships SET created_at = '2026-11-20 15:00:00+00' WHERE organization_id = {org_id}")
        .update()
        .await?;
    let bob_token = token("user_tokens", bob.id, "bob", "vcu").await?;
    let (t, new) = (&f.user_token, format!("{}-hq", f.org));

    let (err, r) = call(&app, TEST, &bob_token, "update_organization", json!({ "org": f.org, "slug": new })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!("only admins can change the organization's settings"));
    let (err, r) =
        call(&app, TEST, &f.project_token, "update_organization", json!({ "org": f.org, "name": "CI" })).await;
    assert!(err, "{r}");
    assert!(r.as_str().unwrap_or("").contains("personal access token"), "{r}");
    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "slug": "Bad Slug" })).await;
    assert!(err, "{r}");
    assert!(r.as_str().unwrap_or("").starts_with("slugs use lowercase letters"), "{r}");
    let other = format!("{}-other", f.org);
    create!(Organization { pid: laravel::str::uuid7(), slug: other.clone(), name: "Other" }).await?;
    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "slug": other })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!("that slug is taken"));

    // Another organization's old slug stays its own
    let other_org = Organization::by_slug(&other).await?.expect("the other organization");
    let renamed = format!("{other}-2");
    other_org.rename_slug(&renamed).await?.expect("renamed");
    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "slug": other })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!("that slug is taken"));
    // Someone outside isn't told it exists
    let email = format!("{}@example.com", laravel::str::uuid7());
    let eve = create!(User { pid: laravel::str::uuid7(), name: "eve", email: email, staff: false }).await?;
    let eve_token = token("user_tokens", eve.id, "eve", "vcu").await?;
    let (err, r) = call(&app, TEST, &eve_token, "update_organization", json!({ "org": f.org, "name": "Eve's" })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!(format!("no organization {} that this token can see", f.org)));

    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "name": "Renamed" })).await;
    assert!(!err, "{r}");
    assert_eq!((r["name"].as_str(), r["slug"].as_str()), (Some("Renamed"), Some(f.org.as_str())));
    let (err, r) = call(&app, TEST, t, "update_organization", json!({ "org": f.org, "slug": new })).await;
    assert!(!err, "{r}");
    assert_eq!(r["slug"], json!(new));
    assert_eq!(r["projects"][0]["project"], json!(format!("{new}/pdfs")));
    // The old slug still names it, and its project
    let (err, r) = call(&app, TEST, t, "get_organization", json!({ "org": f.org })).await;
    assert!(!err, "{r}");
    assert_eq!(r["slug"], json!(new));
    let (err, r) = call(&app, TEST, t, "get_project", json!({ "project": format!("{}/pdfs", f.org) })).await;
    assert!(!err, "{r}");
    assert_eq!(r["project"], json!(format!("{new}/pdfs")));
    Box::pin(settings(&app, t, &new, &bob_token)).await
}

/// `update_organization`'s project settings and billing email: what the settings page edits.
async fn settings(app: &Application, t: &str, org: &str, member: &str) -> laravel::Result<()> {
    const TEST: &str = "admins_update_the_organization";
    let update = |mut args: Value| {
        args["org"] = json!(org);
        call(app, TEST, t, "update_organization", args)
    };
    // New projects start with the defaults for each snapshot's kind, then with one threshold again
    let (err, r) = update(json!({ "project_default_diff_options": true })).await;
    assert!(!err, "{r}");
    assert_eq!(r["project_defaults"]["threshold"], Value::Null);
    assert_eq!(r["project_defaults"]["default_diff_options"], json!(true));
    let (err, r) = update(json!({ "project_threshold": 0.02, "project_comment_when_unchanged": true })).await;
    assert!(!err, "{r}");
    assert_eq!(
        r["project_defaults"],
        json!({ "threshold": 0.02, "default_diff_options": false, "comment_when_unchanged": true })
    );
    let (err, r) = update(json!({ "project_threshold": 1.5 })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!("threshold must be between 0 and 1"));
    // The billing email: lowercased, refused when it isn't one, and cleared with an empty string
    let (err, r) = update(json!({ "billing_email": " Billing@Example.com " })).await;
    assert!(!err, "{r}");
    assert_eq!(r["billing_email"], json!("billing@example.com"));
    let (err, r) = update(json!({ "billing_email": "not an email" })).await;
    assert!(err, "{r}");
    assert_eq!(r, json!("\"not an email\" isn't an email address"));
    let (_, r) = call(app, TEST, member, "get_organization", json!({ "org": org })).await;
    assert_eq!(r["billing_email"], Value::Null, "a member is shown no billing email: {r}");
    let (err, r) = update(json!({ "billing_email": "" })).await;
    assert!(!err, "{r}");
    assert_eq!(r["billing_email"], Value::Null);
    Ok(())
}

/// The GitHub App set up.
fn forges() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_GITHUB_APP_ID", "1")
        .with_env("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key())
        .create()
}

/// update_project links the repository when the person maintains it on GitHub, refuses a writer in today's words, and
/// a project token never links. (New files: today's tests link with a GitHub stub server, not over MCP.)
#[laravel::test(app = forges)]
async fn update_project_links_a_repository_as_the_forge_allows(app: Application) -> laravel::Result<()> {
    Box::pin(mcp_links(app)).await
}

async fn mcp_links(app: Application) -> laravel::Result<()> {
    use laravel::http::client;
    const TEST: &str = "update_project_links_a_repository_as_the_forge_allows";
    let f = fixture().await?;
    let oid = f.organization_id;
    let owner: i64 =
        db::query!("SELECT user_id FROM memberships WHERE organization_id = {oid}").scalar().await?.unwrap();
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({owner}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let github = |role: &str| {
        client::fake()
            .with("api.github.com/repos/acme/web/installation", json!({ "id": 7 }))
            .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
            .with("api.github.com/user/1001", json!({ "id": 1001, "login": "ada" }))
            .with("api.github.com/repos/acme/web/collaborators/ada", client::response().status(204))
            .with("api.github.com/repos/acme/web/collaborators/ada/permission", json!({ "role_name": role }))
            .with(
                "api.github.com/repositories/42",
                json!({ "id": 42, "full_name": "acme/web", "private": false, "license": { "spdx_id": "MIT" } }),
            )
            .with(
                "api.github.com/repos/acme/web",
                json!({ "id": 42, "private": false, "license": { "spdx_id": "MIT" } }),
            )
    };
    let pdfs = format!("{}/pdfs", f.org);
    let link = json!({ "project": pdfs, "repository_url": "https://github.com/acme/web" });

    let (err, r) = call(&app, TEST, &f.project_token, "update_project", link.clone()).await;
    assert!(err && r.to_string().contains("only an admin"), "a project token never links: {r}");
    {
        let _github = github("write");
        let (err, r) = call(&app, TEST, &f.user_token, "update_project", link.clone()).await;
        assert!(err && r.to_string().contains("can link it (you're write)"), "{r}");
    }
    let _github = github("maintain");
    let (err, r) = call(&app, TEST, &f.user_token, "update_project", link).await;
    assert!(!err, "{r}");
    assert_eq!(r["settings"]["repository_url"], "https://github.com/acme/web", "{r}");
    assert_eq!(r["settings"]["forge_app_installed"], true);
    Ok(())
}

/// `delete_project`: an admin with their own token deletes a project, typing its full `org/project` name; a project
/// token and a member are refused, and so is a wrong name. Afterwards the project answers like one that isn't there.
#[laravel::test]
async fn delete_project_takes_an_admin_and_the_projects_full_name(app: Application) -> laravel::Result<()> {
    const TEST: &str = "delete_project_takes_an_admin_and_the_projects_full_name";
    let f = fixture().await?;
    let pdfs = format!("{}/pdfs", f.org);
    let project_id = f.project_id;

    let (err, r) =
        call(&app, TEST, &f.project_token, "delete_project", json!({ "project": pdfs, "confirm": pdfs })).await;
    assert!(err, "a project token never deletes: {r}");

    let email = format!("{}@example.com", laravel::str::uuid7());
    let member = create!(User { pid: laravel::str::uuid7(), name: "member", email: email, staff: false }).await?;
    let org = Organization::find_or_fail(f.organization_id).await?;
    app::testing::fixtures::member(&org, &member, "member").await?;
    let member_token = token("user_tokens", member.id, "agent", "vcu").await?;
    let (err, r) = call(&app, TEST, &member_token, "delete_project", json!({ "project": pdfs, "confirm": pdfs })).await;
    assert!(err, "a member never deletes: {r}");

    let (err, r) =
        call(&app, TEST, &f.user_token, "delete_project", json!({ "project": pdfs, "confirm": "pdfs" })).await;
    assert!(err, "the bare slug isn't the full name: {r}");

    let live: Option<i64> =
        db::query!("SELECT id FROM projects WHERE id = {project_id} AND deleted_at IS NULL").scalar().await?;
    assert!(live.is_some(), "refused calls leave the project alone");

    let (err, r) = call(&app, TEST, &f.user_token, "delete_project", json!({ "project": pdfs, "confirm": pdfs })).await;
    assert!(!err, "{r}");
    assert_eq!(r["deleted"], pdfs);
    assert_eq!(r["purge_after_days"], 7);
    let deleted_by: Option<i64> =
        db::query!("SELECT deleted_by FROM projects WHERE id = {project_id}").scalar().await?;
    assert!(deleted_by.is_some(), "soft-deleted by the admin, as the web app does");

    let (err, r) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": pdfs })).await;
    assert!(err, "gone at once: {r}");
    // Its project token stops authenticating at all.
    app.post("/mcp")
        .header("authorization", format!("Bearer {}", f.project_token))
        .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .header("accept", "application/json, text/event-stream")
        .await
        .assert_status(401);
    Ok(())
}

/// After the organization's slug changes, a project token still answers to its project's old name (resolved to the
/// same organization by id), and still refuses another organization's project.
#[laravel::test]
async fn a_project_token_answers_to_its_projects_old_name(app: Application) -> laravel::Result<()> {
    let f = fixture().await?;
    let new = format!("{}-hq", f.org);
    app::auth::orgs::rename(f.organization_id, &new).await?;
    let get = |project: String| {
        app.post("/mcp")
            .header("authorization", format!("Bearer {}", f.project_token))
            .json(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": "get_project", "arguments": { "project": project } } }))
            .header("accept", "application/json, text/event-stream")
    };
    for name in [format!("{}/pdfs", f.org), format!("{new}/pdfs")] {
        let r = get(name.clone()).await;
        r.assert_ok();
        assert_eq!(r.json()["result"]["isError"].as_bool(), Some(false), "{name}: {}", r.text());
    }
    let r = get(format!("{}/shots", f.org)).await;
    assert_eq!(r.json()["result"]["isError"].as_bool(), Some(true), "{}", r.text());
    Ok(())
}
