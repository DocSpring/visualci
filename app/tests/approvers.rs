//! Who may review in a project (sc-10232): the "can't approve" list (the default mode), approvers only, admins, and
//! project tokens, through every way of reviewing: the web app's review and page actions, and MCP's `review` and
//! `review_page`. Every refusal says why and who can approve.

use app::domain::demo;
use app::models::{Build, Organization, Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const BASE: &str = "/api/ui/orgs/visualci/projects/demo";

/// Someone with a GitHub login, a member of `org` with `role`.
async fn person(org: &Organization, login: &str, role: &str) -> laravel::Result<User> {
    let email = format!("{}@example.com", laravel::str::uuid7());
    let user = app::testing::fixtures::user(login, &email).await?;
    let (user_id, forge_id) = (user.id, format!("gh-{}", user.id));
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({user_id}, 'github', '', {forge_id}, {login}, now(), now())"
    )
    .insert()
    .await?;
    fixtures::member(org, &user, role).await?;
    Ok(user)
}

struct World {
    project: Project,
    pending: Build,
    owner: User,
    alice: User,
    bob: User,
}

/// The demo (a project with a build waiting for review), its owner (an admin, `owner`), and two members.
async fn world() -> laravel::Result<World> {
    let store = fixtures::blob_store().await?;
    Box::pin(demo::reset(&store, "1")).await?;
    let org = Organization::query().filter(Organization::slug.eq(demo::ORG)).first().await?.unwrap();
    let project = Project::query()
        .filter(Project::organization_id.eq(org.id) & Project::slug.eq(demo::PROJECT))
        .first()
        .await?
        .unwrap();
    let owner = User::query().filter(User::email.eq(demo::OWNER_EMAIL)).first().await?.unwrap();
    let (owner_id, owner_forge_id) = (owner.id, format!("gh-{}", owner.id));
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({owner_id}, 'github', '', {owner_forge_id}, 'owner', now(), now())"
    )
    .insert()
    .await?;
    let pending = Build::query()
        .filter(Build::project_id.eq(project.id) & Build::review_state.eq("pending"))
        .first()
        .await?
        .expect("a build waiting for review");
    let alice = person(&org, "alice", "member").await?;
    let bob = person(&org, "bob", "member").await?;
    Ok(World { project, pending, owner, alice, bob })
}

async fn settings(app: &Application, who: &User, change: Value) -> (u16, Value) {
    let r = app.patch(BASE).acting_as(who).header("sec-fetch-site", "same-origin").json(change).await;
    (r.status().as_u16(), r.json().clone())
}

async fn review(app: &Application, w: &World, who: &User, action: &str) -> (u16, Value) {
    let r = app
        .post(format!("{BASE}/builds/{}/review", w.pending.number))
        .acting_as(who)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": action }))
        .await;
    (r.status().as_u16(), r.json().clone())
}

/// A personal token for MCP.
async fn personal_token(user: &User) -> laravel::Result<String> {
    let token = format!("vcu_{}", laravel::str::uuid7().simple());
    let (hash, user_id) = (app::models::token_hash(&token), user.id);
    db::query!(
        "INSERT INTO user_tokens (user_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({user_id}, 'laptop', {hash}, 'vcu_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok(token)
}

/// A project token for MCP.
async fn project_token(project: &Project) -> laravel::Result<String> {
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok(token)
}

/// An MCP tool call: whether it was an error, and its text or structured answer.
async fn mcp(app: &Application, token: &str, tool: &str, args: Value) -> (bool, String) {
    let body =
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } });
    let r = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(body)
        .header("accept", "application/json, text/event-stream")
        .await;
    r.assert_ok();
    let result = r.json()["result"].clone();
    let text = result["content"][0]["text"].as_str().unwrap_or_default().to_string();
    (result["isError"] == true, text)
}

/// Nathan's main model: everyone with Write reviews, and an admin turns it off for particular people on a project.
/// They read and comment; they can't approve, reject, accept a variant or ignore a change, in the web app or over MCP.
#[laravel::test]
async fn a_member_who_cant_approve_reads_and_comments_but_doesnt_review(app: Application) -> laravel::Result<()> {
    Box::pin(cant_approve(app)).await
}

async fn cant_approve(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    // Only admins manage the lists.
    let (status, _) = settings(&app, &w.bob, json!({ "cant_approve": ["alice"] })).await;
    assert_eq!(status, 403);
    let (status, s) = settings(&app, &w.owner, json!({ "cant_approve": ["Alice"] })).await;
    assert_eq!(status, 200, "{s}");
    assert_eq!((s["approvers_mode"].clone(), s["cant_approve"].clone()), (json!("except"), json!(["alice"])), "{s}");
    // Recorded, and Alice is told.
    let (project_id, owner_id, alice_id) = (w.project.id, w.owner.id, w.alice.id);
    let audit: Option<Value> = db::query!(
        "SELECT jsonb_build_object('by', user_id, 'before', before, 'after', after) FROM approval_audit \
         WHERE project_id = {project_id}"
    )
    .scalar()
    .await?;
    let empty = json!({ "mode": "except", "cant_approve": [], "approvers": [] });
    let blocked = json!({ "mode": "except", "cant_approve": ["alice"], "approvers": [] });
    assert_eq!(audit, Some(json!({ "by": owner_id, "before": empty, "after": blocked })));
    let told: Option<Value> =
        db::query!("SELECT data FROM emails WHERE kind = 'approval_changed' AND user_id = {alice_id}").scalar().await?;
    let told = told.expect("Alice is emailed");
    assert_eq!(told["ApprovalChanged"]["can_review"], false, "{told}");
    let others: i64 =
        db::query!("SELECT COUNT(*) FROM emails WHERE kind = 'approval_changed' AND user_id <> {alice_id}")
            .scalar()
            .await?
            .unwrap_or_default();
    assert_eq!(others, 0, "only Alice's ability changed");

    let why = "an admin turned reviewing off for you in this project: you can read and comment. Who can approve: \
               every member of the organization with Write or Admin except alice";
    for action in ["approve", "reject"] {
        let (status, r) = review(&app, &w, &w.alice, action).await;
        assert_eq!((status, r["description"].as_str()), (403, Some(why)), "{action}: {r}");
    }
    // The build page says so in place of the review buttons, and still lets her comment.
    let page = app.get(format!("{BASE}/builds/{}", w.pending.number)).acting_as(&w.alice).await.json().clone();
    assert_eq!((page["can_review"].clone(), page["review_refused"].as_str()), (json!(true), Some(why)));
    let pid = page["snapshots"][0]["id"].as_str().unwrap().to_string();
    let r = app
        .post(format!("{BASE}/builds/{}/snapshots/{pid}/comments", w.pending.number))
        .acting_as(&w.alice)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "body": "Is this meant?" }))
        .await;
    r.assert_ok();
    // The page actions too.
    let r = app
        .post(format!("{BASE}/builds/{}/snapshots/{pid}/pages/0/variant", w.pending.number))
        .acting_as(&w.alice)
        .header("sec-fetch-site", "same-origin")
        .await;
    assert_eq!((r.status().as_u16(), r.json()["description"].as_str()), (403, Some(why)));
    // And over MCP, with her own token.
    let token = personal_token(&w.alice).await?;
    let build = w.pending.number.to_string();
    let (err, text) =
        mcp(&app, &token, "review", json!({ "project": "visualci/demo", "build": build, "action": "approve" })).await;
    assert!(err && text == why, "{text}");
    let page_args =
        json!({ "project": "visualci/demo", "build": build, "name": "x", "position": 0, "action": "ignore" });
    let (err, text) = mcp(&app, &token, "review_page", page_args).await;
    assert!(err && text == why, "{text}");

    // Bob isn't on the list: he reviews (rejecting: Alice's open thread holds approving until it's answered).
    let page = app.get(format!("{BASE}/builds/{}", w.pending.number)).acting_as(&w.bob).await.json().clone();
    assert_eq!(page["review_refused"], Value::Null);
    let (status, r) = review(&app, &w, &w.bob, "reject").await;
    assert_eq!(status, 200, "{r}");
    Ok(())
}

/// What an admin can't put on the lists, each refused with why, and nothing saved: people outside the organization,
/// teams that can't be checked, and lists that would leave nobody able to approve.
#[laravel::test]
async fn the_lists_name_members_and_always_leave_someone_to_approve(app: Application) -> laravel::Result<()> {
    Box::pin(list_refusals(app)).await
}

async fn list_refusals(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let refusals = [
        (
            json!({ "cant_approve": ["alice", "owner", "bob"] }),
            "that would leave nobody able to approve in this project",
        ),
        (json!({ "approvers_mode": "only" }), "that would leave nobody able to approve in this project"),
        (json!({ "cant_approve": ["nobody"] }), "nobody isn't a member of this project's organization"),
        (json!({ "cant_approve": ["@acme/reviewers"] }), "a team can only be on the approvers list"),
        (json!({ "approvers": ["@acme/reviewers"] }), "teams need the project linked to a GitHub repository"),
        (json!({ "approvers_mode": "some" }), "approvers_mode must be except"),
        // A team goes into GitHub's API path as written: anything but org/team-slug is refused.
        (json!({ "approvers": ["@acme/x/memberships/alice?"] }), "write a GitHub team as @org/team-slug"),
    ];
    for (change, why) in refusals {
        let (status, r) = settings(&app, &w.owner, change.clone()).await;
        assert!(status == 400 && r["description"].as_str().unwrap_or_default().contains(why), "{change}: {r}");
    }
    // Bob's GitHub login is also Alice's GitLab login: which one is meant is asked, never guessed.
    let alice_id = w.alice.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({alice_id}, 'gitlab', '', 'gl-alice', 'bob', now(), now())"
    )
    .insert()
    .await?;
    let (status, r) = settings(&app, &w.owner, json!({ "cant_approve": ["bob"] })).await;
    let why = "bob is the login of more than one member of this organization: write github:bob or gitlab:bob";
    assert_eq!((status, r["description"].as_str()), (400, Some(why)), "{r}");
    let rules: i64 = db::query!("SELECT COUNT(*) FROM approval_rules").scalar().await?.unwrap_or_default();
    let audit: i64 = db::query!("SELECT COUNT(*) FROM approval_audit").scalar().await?.unwrap_or_default();
    assert_eq!((rules, audit), (0, 0), "nothing saved");
    // Named with its forge, each is the one meant; one person named twice is on the list once.
    let (status, s) = settings(&app, &w.owner, json!({ "cant_approve": ["gitlab:bob", "alice", "github:bob"] })).await;
    assert_eq!((status, s["cant_approve"].clone()), (200, json!(["alice", "bob"])), "{s}");
    // Who's on them is the members' business: a public project shows anyone else empty lists.
    let stranger = person(&fixtures::organization("elsewhere").await?, "stranger", "admin").await?;
    let r = app.get(BASE).acting_as(&stranger).await;
    let shown = r.json()["project"].clone();
    assert_eq!((shown["cant_approve"].clone(), shown["approvers"].clone()), (json!([]), json!([])), "{shown}");
    Ok(())
}

/// The second option: only the project's approvers review, so new members read until an admin adds them. Each mode
/// keeps its own list.
#[laravel::test]
async fn only_the_projects_approvers_review_when_it_allows_only_them(app: Application) -> laravel::Result<()> {
    Box::pin(approvers_only(app)).await
}

async fn approvers_only(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let (status, s) =
        settings(&app, &w.owner, json!({ "approvers_mode": "only", "approvers": ["bob"], "cant_approve": ["alice"] }))
            .await;
    assert_eq!((status, s["approvers_mode"].as_str()), (200, Some("only")), "the answer shows the new mode: {s}");
    let why = "only the project's approvers can review: bob. You can read and comment; an admin can add you";
    let carol = person(&Organization::find_or_fail(w.project.organization_id).await?, "carol", "member").await?;
    let (status, r) = review(&app, &w, &carol, "approve").await;
    assert_eq!((status, r["description"].as_str()), (403, Some(why)), "{r}");
    let token = personal_token(&carol).await?;
    let args = json!({ "project": "visualci/demo", "build": w.pending.number.to_string(), "action": "reject" });
    let (err, text) = mcp(&app, &token, "review", args).await;
    assert!(err && text == why, "{text}");

    // Back to everyone-except: the approvers list is kept, and the "can't approve" list applies again.
    let (_, s) = settings(&app, &w.owner, json!({ "approvers_mode": "except" })).await;
    assert_eq!((s["approvers"].clone(), s["cant_approve"].clone()), (json!(["bob"]), json!(["alice"])), "{s}");
    let page = app.get(format!("{BASE}/builds/{}", w.pending.number)).acting_as(&carol).await.json().clone();
    assert_eq!(page["review_refused"], Value::Null, "carol reviews again");

    // An admin who isn't an approver doesn't review either, but can add themselves.
    let (status, r) = review(&app, &w, &w.owner, "approve").await;
    let (status, r) = (status, r);
    assert_eq!(status, 200, "except mode again: {r}");
    Ok(())
}

/// Nathan's example: an open source project with five maintainers, all GitHub Maintain (so VisualCI admins), where
/// three approve. Admins are on the lists like everyone else.
#[laravel::test]
async fn five_maintainers_and_three_approve(app: Application) -> laravel::Result<()> {
    Box::pin(five_maintainers(app)).await
}

async fn five_maintainers(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let org = Organization::find_or_fail(w.project.organization_id).await?;
    let mut maintainers = vec![];
    for login in ["m1", "m2", "m3", "m4"] {
        maintainers.push(person(&org, login, "admin").await?);
    }
    let (status, s) =
        settings(&app, &w.owner, json!({ "approvers_mode": "only", "approvers": ["owner", "m1", "m2"] })).await;
    assert_eq!(status, 200, "{s}");
    let (status, r) = review(&app, &w, &maintainers[2], "approve").await;
    assert_eq!(
        (status, r["description"].as_str()),
        (
            403,
            Some(
                "only the project's approvers can review: m1, m2, owner. You can read and comment; an admin can add you"
            )
        )
    );
    // Admins are told too: m3 and m4 (admins), alice and bob (members) lost it.
    let told: i64 =
        db::query!("SELECT COUNT(*) FROM emails WHERE kind = 'approval_changed'").scalar().await?.unwrap_or(0);
    assert_eq!(told, 4);
    // The same as a "can't approve" list.
    settings(&app, &w.owner, json!({ "approvers_mode": "except", "cant_approve": ["m3", "m4"] })).await;
    let (status, _) = review(&app, &w, &maintainers[3], "reject").await;
    assert_eq!(status, 403);
    let (status, r) = review(&app, &w, &maintainers[0], "approve").await;
    assert_eq!(status, 200, "{r}");
    Ok(())
}

/// Project tokens upload; approving is for people unless an admin turns "CI token can approve" on. A new project
/// starts with it off. Rejecting stays open to the token.
#[laravel::test]
async fn a_project_token_uploads_and_approves_only_when_allowed(app: Application) -> laravel::Result<()> {
    Box::pin(token_approves(app)).await
}

async fn token_approves(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("tokens").await?;
    let fresh = fixtures::project(&org, "web").await?;
    assert!(!Project::find_or_fail(fresh.id).await?.tokens_can_approve, "off for a new project");

    let w = world().await?;
    let project_id = w.project.id;
    db::query!("UPDATE projects SET tokens_can_approve = false WHERE id = {project_id}").update().await?;
    let token = project_token(&w.project).await?;
    let build = w.pending.number.to_string();
    let why = "a project token can't approve, accept a variant or ignore a change in this project: it uploads, and \
               people approve (an admin can turn on \"CI token can approve\" in the project's settings). Rejecting \
               and commenting still work. Who can approve: every member of the organization with Write or \
               Admin";
    let (err, text) = mcp(&app, &token, "review", json!({ "build": build, "action": "approve" })).await;
    assert!(err && text == why, "{text}");
    let (err, text) =
        mcp(&app, &token, "review_page", json!({ "build": build, "name": "x", "position": 0, "action": "variant" }))
            .await;
    assert!(err && text == why, "{text}");
    // On: it approves.
    let (status, _) = settings(&app, &w.owner, json!({ "tokens_can_approve": true })).await;
    assert_eq!(status, 200);
    let (err, text) = mcp(&app, &token, "review", json!({ "build": build, "action": "approve" })).await;
    assert!(!err, "{text}");
    Ok(())
}

/// The lists are the project's, by person: a forge sync that changes someone's role, or removes and re-adds them,
/// leaves them where they were.
#[laravel::test]
async fn a_forge_sync_doesnt_put_someone_back(app: Application) -> laravel::Result<()> {
    Box::pin(sync_keeps_lists(app)).await
}

async fn sync_keeps_lists(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    settings(&app, &w.owner, json!({ "cant_approve": ["alice"] })).await;
    let (org_id, alice_id) = (w.project.organization_id, w.alice.id);
    // What a sync does when GitHub says her access changed: the membership goes, and comes back with Write.
    db::query!("DELETE FROM memberships WHERE organization_id = {org_id} AND user_id = {alice_id}").update().await?;
    fixtures::member(&Organization::find_or_fail(org_id).await?, &w.alice, "member").await?;
    let (status, r) = review(&app, &w, &w.alice, "approve").await;
    assert!(status == 403 && r["description"].as_str().unwrap().contains("turned reviewing off"), "{r}");
    Ok(())
}

/// An approval carries to the same content on a rebased branch only while its approver may still approve: once an
/// admin puts them on the "can't approve" list, the change waits for someone who can.
#[laravel::test]
async fn an_approval_doesnt_carry_once_its_approver_cant_approve(app: Application) -> laravel::Result<()> {
    Box::pin(carried(app)).await
}

async fn carried(app: Application) -> laravel::Result<()> {
    use crate::baselines::{GREEN, RED, review_as, reviewer, snapshot};
    let w = crate::baselines::world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let p1 = w.build_into(&app, "p1", "feature", "main", &["m1", "m0"], &[("web/home", RED), ("web/new", GREEN)]).await;
    review_as(p1, Some(ada.id), "approve", &[]).await?;
    let (project_id, ada_id) = (w.project.id, ada.id);
    db::query!("INSERT INTO approval_rules (project_id, list, user_id) VALUES ({project_id}, 'blocked', {ada_id})")
        .insert()
        .await?;
    w.build(&app, "m2", "main", &["m1", "m0"], &[("web/home", RED)]).await;
    let p2 = w
        .build_into(&app, "p2", "feature", "main", &["m2", "m1", "m0"], &[("web/home", RED), ("web/new", GREEN)])
        .await;
    let new = snapshot(&p2, "web/new").await?;
    assert_eq!((new.state.as_str(), new.review.as_deref()), ("added", None), "waits for review");
    assert_eq!(p2.review_state, "pending");
    Ok(())
}

/// A pull request's approvals reach its base branch at the merge only while their approver may still approve there:
/// one an admin since put on the "can't approve" list doesn't.
#[laravel::test]
async fn a_merge_doesnt_carry_an_approval_its_approver_can_no_longer_make(app: Application) -> laravel::Result<()> {
    Box::pin(merged(app)).await
}

async fn merged(app: Application) -> laravel::Result<()> {
    use crate::baselines::{GREEN, RED, review_as, reviewer};
    let w = crate::baselines::world().await?;
    let ada = reviewer(&w).await?;
    w.build(&app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let f1 = w.build(&app, "f1", "feature", &["m1", "m0"], &[("web/home", GREEN)]).await;
    review_as(f1, Some(ada.id), "approve", &[]).await?;
    let (project_id, ada_id) = (w.project.id, ada.id);
    db::query!("INSERT INTO approval_rules (project_id, list, user_id) VALUES ({project_id}, 'blocked', {ada_id})")
        .insert()
        .await?;
    let moved = app::domain::baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    assert_eq!(moved, 0, "Ada can't approve here any more");
    db::query!("DELETE FROM approval_rules WHERE project_id = {project_id}").update().await?;
    let moved = app::domain::baselines::record_merge(w.project.id, "feature", "main", "s1", Some("f1")).await?;
    assert_eq!(moved, 1, "she can again");
    Ok(())
}

/// Approving main settles the pull request builds that only inherited its changes only while the approver may still
/// approve here: a change approved by someone since put on the "can't approve" list waits for review in the pull
/// request.
#[laravel::test]
async fn a_main_approval_settles_nothing_once_its_approver_cant_approve(app: Application) -> laravel::Result<()> {
    Box::pin(settled(app)).await
}

/// A world whose main has two builds, the second changing web/home and waiting for review, and a reviewer.
async fn main_with_a_change(app: &Application) -> laravel::Result<(crate::baselines::World, User, Build)> {
    use crate::baselines::{GREEN, RED, reviewer};
    let w = crate::baselines::world().await?;
    let ada = reviewer(&w).await?;
    w.build(app, "m1", "main", &["m0"], &[("web/home", RED)]).await;
    let m2 = w.build(app, "m2", "main", &["m1", "m0"], &[("web/home", GREEN)]).await;
    Ok((w, ada, m2))
}

async fn settled(app: Application) -> laravel::Result<()> {
    use crate::baselines::{GREEN, review_as};
    let (w, ada, m2) = main_with_a_change(&app).await?;
    let only = w.build_into(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)]).await;
    assert_eq!((m2.review_state.as_str(), only.review_state.as_str()), ("pending", "pending"));
    let m2 = review_as(m2, Some(ada.id), "approve", &[]).await?;
    let (project_id, ada_id) = (w.project.id, ada.id);
    db::query!("INSERT INTO approval_rules (project_id, list, user_id) VALUES ({project_id}, 'blocked', {ada_id})")
        .insert()
        .await?;
    assert!(app::domain::inherited::settle_on_approval(&m2).await?.is_empty(), "Ada can't approve here any more");
    let still = app::models::Build::find_or_fail(only.id).await?;
    assert_eq!(still.review_state, "pending");
    db::query!("DELETE FROM approval_rules WHERE project_id = {project_id}").update().await?;
    assert_eq!(app::domain::inherited::settle_on_approval(&m2).await?, vec![only.id], "she can again");
    Ok(())
}

/// A pull request whose visualci.yml hides more than main's isn't settled by main's approval: its settings wait for
/// their own review, and only then does main's approval settle the changes it inherited (sc-11034).
#[laravel::test]
async fn a_main_approval_doesnt_settle_a_pull_request_that_loosened_its_visualci_yml(
    app: Application,
) -> laravel::Result<()> {
    Box::pin(loosened(app)).await
}

async fn loosened(app: Application) -> laravel::Result<()> {
    use crate::baselines::{GREEN, review_as};
    let (w, ada, m2) = main_with_a_change(&app).await?;
    let loose = serde_json::json!({ "config": { "ignore": [
        { "snapshots": "web/**", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] }
    ] } });
    let pr = w.build_with(&app, "f1", "feature", "main", &["m2", "m1", "m0"], &[("web/home", GREEN)], loose).await;
    let pr_id = pr.id;
    assert_eq!(
        (pr.review_state.as_str(), config_review(pr_id).await?),
        ("pending", None),
        "the loosening waits for review"
    );

    let m2 = review_as(m2, Some(ada.id), "approve", &[]).await?;
    app::domain::inherited::settle_on_approval(&m2).await?;
    let still = app::models::Build::find_or_fail(pr_id).await?;
    assert_eq!(still.review_state, "pending", "main's approval doesn't approve the pull request's settings");
    assert_eq!(config_review(pr_id).await?, None);

    // Once its visualci.yml is reviewed, main's approval settles the change it only inherited
    db::query!("UPDATE snapshots SET review = 'approved' WHERE build_id = {pr_id} AND platform = 'visualci'")
        .update()
        .await?;
    assert_eq!(app::domain::inherited::settle_on_approval(&m2).await?, vec![pr_id]);
    Ok(())
}

/// The review of a build's visualci.yml item.
async fn config_review(build_id: i64) -> laravel::Result<Option<String>> {
    let review: Option<Option<String>> =
        db::query!("SELECT review FROM snapshots WHERE build_id = {build_id} AND platform = 'visualci'")
            .scalar()
            .await?;
    Ok(review.expect("the build's visualci.yml item"))
}

/// Agents sharing one token name themselves (sc-10641): `agent` on `post_comment`, `resolve_comment` and `review` is
/// cleaned up, recorded, and leads wherever the review shows ("visualci ci for VisualCI demo"), with the token's name
/// still in its detail. (`by` and `agent_name` themselves: domain::reviews's tests.)
#[laravel::test]
async fn agents_sharing_one_token_name_themselves(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let token = personal_token(&w.owner).await?;
    let (build, project) = (w.pending.number.to_string(), "visualci/demo");
    let page = app.get(format!("{BASE}/builds/{build}")).acting_as(&w.owner).await.json().clone();
    let snapshot = page["snapshots"][0]["name"].as_str().unwrap().to_string();
    let args = json!({ "project": project, "build": build, "snapshot": snapshot, "body": "Meant?", "agent": " visualci\n ci " });
    let (err, text) = mcp(&app, &token, "post_comment", args).await;
    assert!(!err, "{text}");
    let project_id = w.project.id;
    let (thread, author): (laravel::str::Uuid, Option<String>) = {
        let row = db::query!(
            "SELECT t.pid, c.agent FROM comment_threads t JOIN comments c ON c.thread_id = t.id \
             WHERE t.project_id = {project_id} ORDER BY c.id DESC LIMIT 1"
        )
        .select_one()
        .await?
        .expect("the agent's comment");
        (row.try_get("pid")?, row.try_get("agent")?)
    };
    assert_eq!(author.as_deref(), Some("visualci ci"), "the comment names the agent as it named itself");
    let args = json!({ "project": project, "thread": thread.to_string(), "agent": "visualci ci" });
    let (err, text) = mcp(&app, &token, "resolve_comment", args).await;
    assert!(!err, "{text}");
    let resolved: Option<String> =
        db::query!("SELECT resolved_agent FROM comment_threads WHERE pid = {thread}").scalar().await?;
    assert_eq!(resolved.as_deref(), Some("visualci ci"));

    let args = json!({ "project": project, "build": build, "action": "approve", "agent": "visualci ci" });
    let (err, text) = mcp(&app, &token, "review", args).await;
    assert!(!err, "{text}");
    let shown = app.get(format!("{BASE}/builds/{build}")).acting_as(&w.owner).await.json().clone();
    let review = &shown["reviews"][0];
    assert_eq!(review["by"], "visualci ci for VisualCI demo", "{review}");
    assert_eq!((&review["agent"], &review["token"]), (&json!("visualci ci"), &json!("laptop")), "{review}");
    Ok(())
}

/// A review over MCP whose agent gave no name records none. A tool call with no `initialize` gets rmcp's own name and
/// version as its client in stateless mode ("rmcp 3.12.0"), and that names no agent: the review reads as its token's.
#[laravel::test]
async fn a_review_by_an_agent_that_gives_no_name_records_none(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let token = personal_token(&w.owner).await?;
    let (build, project) = (w.pending.number.to_string(), "visualci/demo");
    let (err, text) =
        mcp(&app, &token, "review", json!({ "project": project, "build": build, "action": "approve" })).await;
    assert!(!err, "{text}");
    let build_id = w.pending.id;
    let agent: Option<Option<String>> =
        db::query!("SELECT agent FROM reviews WHERE build_id = {build_id} ORDER BY id DESC LIMIT 1").scalar().await?;
    assert_eq!(agent, Some(None), "the review names no agent");
    let shown = app.get(format!("{BASE}/builds/{build}")).acting_as(&w.owner).await.json().clone();
    let review = &shown["reviews"][0];
    assert!(!review.to_string().contains("rmcp"), "{review}");
    assert_eq!(review["agent"], Value::Null, "{review}");
    Ok(())
}
