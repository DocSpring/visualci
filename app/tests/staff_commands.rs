//! The staff commands ported from the Loco server's tasks: the same arguments, the same changes, idempotent where those
//! were, and the same refusals.

use app::models::{Membership, Organization, User};
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;

async fn person(name: &str, email: &str) -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

async fn org(slug: &str) -> laravel::Result<Organization> {
    create!(Organization { pid: laravel::str::uuid7(), slug: slug, name: "Acme" }).await
}

#[laravel::test]
async fn user_set_staff_turns_staff_on_and_off(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    for _ in 0..2 {
        app.command("user:set-staff --email Ada@Example.com --staff true")
            .await
            .assert_successful()
            .assert_output_contains("staff true");
        assert!(User::find_or_fail(ada.id).await?.staff);
    }
    app.command("user:set-staff --email ada@example.com --staff false").await.assert_successful();
    assert!(!User::find_or_fail(ada.id).await?.staff);
    app.command("user:set-staff --email nobody@example.com --staff true")
        .await
        .assert_failed()
        .assert_error_output_contains("no user nobody@example.com");
    app.command("user:set-staff --email ada@example.com --staff maybe").await.assert_failed();
    Ok(())
}

/// Taking staff away revokes their admin connections (tokens and a code not yet exchanged), and only those.
#[laravel::test]
async fn user_set_staff_false_revokes_admin_connections(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let subject = ada.pid.to_string();
    // Admin tokens are bound to the admin endpoint; mcp tokens to the MCP endpoint.
    let admin_resource = app::mcp::admin::resource();
    let mcp_resource = admin_resource.trim_end_matches("/admin").to_string();
    let row = |family: &str, n: &str, scope: &str, resource: &str| {
        let (family, scope, access, refresh, resource) = (
            family.to_string(),
            scope.to_string(),
            format!("access-{n}"),
            format!("refresh-{n}"),
            resource.to_string(),
        );
        let subject = subject.clone();
        async move {
            db::query!(
                "INSERT INTO oauth_tokens (family_id, client_key, client_id, subject, access_hash, refresh_hash, \
                   resource, scope, created_at, access_expires_at, refresh_expires_at) \
                 VALUES ({family}, 'k', 'c', {subject}, {access}, {refresh}, {resource}, {scope}, 1, \
                   9999999999999999, 9999999999999999)"
            )
            .insert()
            .await
        }
    };
    row("fam-admin", "1", "admin", &admin_resource).await?;
    row("fam-mcp", "2", "mcp", &mcp_resource).await?;
    db::query!(
        "INSERT INTO oauth_codes (code_hash, family_id, client_key, client_id, subject, redirect_uri, code_challenge, \
           resource, scope, created_at, expires_at) \
         VALUES ('code-1', 'fam-code', 'k', 'c', {subject}, 'http://127.0.0.1/cb', 'x', {admin_resource}, \
           'admin', 1, 9999999999999999)"
    )
    .insert()
    .await?;
    app.command("user:set-staff --email ada@example.com --staff true").await.assert_successful();
    app.command("user:set-staff --email ada@example.com --staff false")
        .await
        .assert_successful()
        .assert_output_contains("2 admin connections revoked");
    let revoked = |family: &'static str| async move {
        let at: Option<Option<i64>> =
            db::query!("SELECT revoked_at FROM oauth_families WHERE family_id = {family}").scalar().await?;
        Ok::<bool, laravel::Error>(at.flatten().is_some())
    };
    assert!(revoked("fam-admin").await? && revoked("fam-code").await?, "the admin token and the pending code");
    assert!(!revoked("fam-mcp").await?, "their mcp connection stays");
    let token_revoked: Option<Option<i64>> =
        db::query!("SELECT revoked_at FROM oauth_tokens WHERE family_id = 'fam-admin'").scalar().await?;
    assert!(token_revoked.flatten().is_some());
    // Again: nothing left to revoke
    app.command("user:set-staff --email ada@example.com --staff false")
        .await
        .assert_successful()
        .assert_output_contains("0 admin connections revoked");
    Ok(())
}

#[laravel::test]
async fn org_add_member_adds_or_changes_a_role_as_staff(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let bea = person("Bea", "bea@example.com").await?;
    let bea_id = bea.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, forge_user_id, login, created_at, updated_at) \
         VALUES ({bea_id}, 'github', '42', 'BeaCodes', now(), now())"
    )
    .insert()
    .await?;
    let acme_id = org("acme").await?.id;
    let membership = |user: i64| async move {
        Membership::query()
            .filter(Membership::organization_id.eq(acme_id))
            .filter(Membership::user_id.eq(user))
            .first()
            .await
    };

    // By email, as a member by default; again changes nothing
    for _ in 0..2 {
        app.command("org:add-member --org acme --user ada@example.com")
            .await
            .assert_successful()
            .assert_output_contains("ada@example.com is now member of acme (staff)");
    }
    let m = membership(ada.id).await?.expect("a membership");
    assert_eq!((m.role.as_str(), m.source.as_str()), ("member", "staff"));
    let ada_id = ada.id;
    let joined: i64 = db::query!("SELECT count(*) FROM emails WHERE kind = 'added_to_org' AND user_id = {ada_id}")
        .scalar()
        .await?
        .unwrap_or(0);
    assert_eq!(joined, 1, "told once, when they joined");

    // A forge membership is taken over: the role changes and the source becomes staff, so the sync leaves it alone
    db::query!(
        "INSERT INTO memberships (organization_id, user_id, role, source, synced_at, created_at, updated_at) \
         VALUES ({acme_id}, {bea_id}, 'read', 'github', now(), now(), now())"
    )
    .insert()
    .await?;
    app.command("org:add-member --org acme --user @beacodes --role admin").await.assert_successful();
    let m = membership(bea.id).await?.expect("a membership");
    assert_eq!((m.role.as_str(), m.source.as_str(), m.synced_at.is_none()), ("admin", "staff", true));

    app.command("org:add-member --org acme --user ada@example.com --role owner")
        .await
        .assert_failed()
        .assert_error_output_contains("role must be admin, member or read");
    app.command("org:add-member --org nope --user ada@example.com")
        .await
        .assert_failed()
        .assert_error_output_contains("no organization nope");
    app.command("org:add-member --org acme --user ghost")
        .await
        .assert_failed()
        .assert_error_output_contains("no user with the email or forge login ghost");
    Ok(())
}

#[laravel::test]
async fn org_set_plan_puts_an_organization_on_a_plan(app: Application) -> laravel::Result<()> {
    let acme = org("acme").await?;
    for plan in ["staff", "team", "team", "free"] {
        app.command(&format!("org:set-plan --org acme --plan {plan}"))
            .await
            .assert_successful()
            .assert_output_contains(&format!("acme is on the {plan} plan"));
        assert_eq!(Organization::find_or_fail(acme.id).await?.plan, plan);
    }
    app.command("org:set-plan --org acme --plan gold")
        .await
        .assert_failed()
        .assert_error_output_contains("plan must be free, team or staff");
    app.command("org:set-plan --org nope --plan team")
        .await
        .assert_failed()
        .assert_error_output_contains("no organization nope");
    Ok(())
}

#[laravel::test]
async fn org_delete_deletes_only_an_empty_organization(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let busy = org("busy").await?;
    create!(app::models::Project { pid: laravel::str::uuid7(), organization_id: busy.id, slug: "docs", name: "Docs" })
        .await?;
    app.command("org:delete --org busy")
        .await
        .assert_failed()
        .assert_error_output_contains("busy has 1 projects; not deleting it");

    let paying = org("paying").await?;
    let paying_id = paying.id;
    db::query!("UPDATE organizations SET stripe_subscription_id = 'sub_1' WHERE id = {paying_id}").update().await?;
    app.command("org:delete --org paying")
        .await
        .assert_failed()
        .assert_error_output_contains("paying has a Stripe subscription; not deleting it");

    // A Stripe customer is checked (and deleted) in Stripe: without Stripe configured, it's refused
    let customer = org("customer").await?;
    let customer_id = customer.id;
    db::query!("UPDATE organizations SET stripe_customer_id = 'cus_1' WHERE id = {customer_id}").update().await?;
    app.command("org:delete --org customer")
        .await
        .assert_failed()
        .assert_error_output_contains("Stripe isn't configured");

    let empty = org("empty").await?;
    app::testing::fixtures::member(&empty, &ada, "admin").await?;
    app.command("org:delete --org empty")
        .await
        .assert_successful()
        .assert_output_contains("deleted organization empty");
    assert!(Organization::find(empty.id).await?.is_none());
    assert!(User::find(ada.id).await?.is_some(), "its members stay");
    app.command("org:delete --org empty").await.assert_failed().assert_error_output_contains("no organization empty");
    Ok(())
}

#[laravel::test]
async fn stripe_setup_needs_stripe(app: Application) -> laravel::Result<()> {
    app.command("stripe:setup").await.assert_failed().assert_error_output_contains("Stripe isn't configured");
    Ok(())
}

/// github:link-installation records an installation as set up for an organization (the checklist then counts the
/// App as installed there), refuses one set up elsewhere, and audits each run.
#[laravel::test]
async fn github_link_installation_links_audits_and_refuses_a_move(app: Application) -> laravel::Result<()> {
    let ada = person("Ada", "ada@example.com").await?;
    let acme = org("acme").await?;
    let other = org("other").await?;
    let link = "github:link-installation --installation 187 --org acme --account-id 320 --account-login Acme \
                --account-type Organization --set-up-by ada@example.com --reason cutover";
    for _ in 0..2 {
        app.command(link)
            .await
            .assert_successful()
            .assert_output_contains("installation 187 (Acme) is set up for acme");
    }
    let (org_id, set_up_by, login): (Option<i64>, Option<i64>, String) = {
        let row = db::query!(
            "SELECT organization_id, set_up_by, account_login FROM github_installations WHERE installation_id = '187'"
        )
        .select_one()
        .await?
        .unwrap();
        (row.try_get("organization_id")?, row.try_get("set_up_by")?, row.try_get("account_login")?)
    };
    assert_eq!((org_id, set_up_by, login.as_str()), (Some(acme.id), Some(ada.id), "Acme"));
    let audits: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM admin_audit WHERE tool = 'github:link-installation' AND reason = 'cutover' \
           AND arguments->>'org' = 'acme' AND client = 'console' AND ok"
    )
    .scalar()
    .await?;
    assert_eq!(audits, Some(2));
    let steps = app::auth::setup::state(acme.id, None).await?;
    assert_eq!(steps["steps"][0], json!({ "key": "install_github_app", "done": true }));

    app.command(&link.replace("--org acme", "--org other"))
        .await
        .assert_failed()
        .assert_error_output_contains("installation 187 is set up for acme");
    let other_id = other.id;
    let moved: Option<i64> =
        db::query!("SELECT COUNT(*) FROM github_installations WHERE organization_id = {other_id}").scalar().await?;
    assert_eq!(moved, Some(0));
    app.command(&link.replace("Organization", "Team")).await.assert_failed();
    app.command(&link.replace("ada@example.com", "nobody"))
        .await
        .assert_failed()
        .assert_error_output_contains("no user");
    Ok(())
}

/// A grant from the console, as the admin MCP's: a project whose licence is prose counts while its repository is
/// public, with the reason shown and an audit row; a short reason is refused; `--revoke` takes it back.
#[laravel::test]
async fn project_grant_open_source_counts_a_public_project(app: Application) -> laravel::Result<()> {
    let acme = app::testing::fixtures::organization("acme").await?;
    let zint = app::testing::fixtures::project(&acme, "zint").await?;
    let id = zint.id;
    db::query!("UPDATE projects SET repository_public = true, public = true WHERE id = {id}").update().await?;
    app.command("project:grant-open-source --project acme/zint --reason ok")
        .await
        .assert_failed()
        .assert_error_output_contains("give a reason");
    app.command("project:grant-open-source --project acme/nope --reason \"library BSD-3-Clause\"")
        .await
        .assert_failed()
        .assert_error_output_contains("no project acme/nope");
    app.command("project:grant-open-source --project acme/zint --reason \"library BSD-3-Clause, frontends GPL\"")
        .await
        .assert_successful()
        .assert_output_contains("acme/zint: open source true, open source pool yes");
    let p = app::models::Project::find_or_fail(id).await?;
    assert!(p.open_source && app::domain::credits::counts_as_open_source(&p));
    assert_eq!(p.open_source_granted_reason.as_deref(), Some("library BSD-3-Clause, frontends GPL"));
    let audited: Option<i64> =
        db::query!("SELECT count(*) FROM admin_audit WHERE client = 'console' AND tool = 'project:grant-open-source'")
            .scalar()
            .await?;
    assert_eq!(audited, Some(1));
    app.command("project:grant-open-source --project acme/zint --reason \"a test, taken back\" --revoke")
        .await
        .assert_successful();
    assert_eq!(app::models::Project::find_or_fail(id).await?.open_source_granted_reason, None);
    Ok(())
}
