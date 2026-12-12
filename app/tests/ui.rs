//! The web app's JSON API for projects, builds, snapshots, reviews and comments (`/api/ui/...`): the answers and
//! rules ported from the Loco server's request tests (demo, public projects, access): who may see a project, who may
//! change or review it, and what someone outside a public project sees.

use crate::github_key::app_key;
use app::domain::demo;
use app::models::{Build, Organization, Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn person(name: &str) -> laravel::Result<User> {
    let email = format!("{}@example.com", laravel::str::uuid7());
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

/// The demo, rebuilt: a public project with four builds, one waiting for review.
async fn demo_world() -> laravel::Result<(Project, User, Build)> {
    let store = fixtures::blob_store().await?;
    Box::pin(demo::reset(&store, "1")).await?;
    let org = Organization::query().filter(Organization::slug.eq(demo::ORG)).first().await?.unwrap();
    let project = Project::query()
        .filter(Project::organization_id.eq(org.id) & Project::slug.eq(demo::PROJECT))
        .first()
        .await?
        .unwrap();
    let owner = User::query().filter(User::email.eq(demo::OWNER_EMAIL)).first().await?.unwrap();
    let pending = Build::query()
        .filter(Build::project_id.eq(project.id) & Build::review_state.eq("pending"))
        .first()
        .await?
        .expect("a build waiting for review");
    Ok((project, owner, pending))
}

#[laravel::test]
async fn anyone_reads_the_demo_and_nobody_outside_changes_it(app: Application) -> laravel::Result<()> {
    Box::pin(reads_the_demo(app)).await
}

async fn reads_the_demo(app: Application) -> laravel::Result<()> {
    let (_, _, pending) = demo_world().await?;
    let base = "/api/ui/orgs/visualci/projects/demo";

    // Signed out: the project and a build, read-only, with no tokens.
    let project = app.get(base).await;
    project.assert_ok();
    let project = project.json().clone();
    assert_eq!(project["member"], false);
    assert_eq!(project["role"], "read");
    assert_eq!(project["tokens"], json!([]));
    let build = app.get(format!("{base}/builds/{}", pending.number)).await;
    build.assert_ok();
    let build = build.json().clone();
    assert_eq!(build["can_review"], false);
    assert!(!build["snapshots"].as_array().unwrap().is_empty());
    // A snapshot's page, read-only too.
    let pid = build["snapshots"][0]["id"].as_str().unwrap().to_string();
    let snapshot = app.get(format!("{base}/builds/{}/snapshots/{pid}", pending.number)).await;
    snapshot.assert_ok();
    assert_eq!(snapshot.json()["can_review"], false);

    // Signed out, a review is a 401; signed in but not a member, it's refused, and the build still waits.
    let review = json!({ "action": "approve" });
    app.post(format!("{base}/builds/{}/review", pending.number))
        .header("sec-fetch-site", "same-origin")
        .json(review.clone())
        .await
        .assert_status(401);
    let outsider = person("Outsider").await?;
    let refused = app
        .post(format!("{base}/builds/{}/review", pending.number))
        .acting_as(&outsider)
        .header("sec-fetch-site", "same-origin")
        .json(review)
        .await;
    assert!(refused.status().is_client_error(), "{}", refused.status());
    assert_eq!(Build::find_or_fail(pending.id).await?.review_state, "pending");

    // A private project stays invisible to outsiders, signed in or not.
    let theirs = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    fixtures::project(&theirs, "default").await?;
    let private = format!("/api/ui/orgs/{}/projects/default", theirs.slug);
    app.get(&private).await.assert_status(404);
    let r = app.get(&private).acting_as(&outsider).await;
    r.assert_status(404);
    assert_eq!(r.json(), json!({ "error": "not_found", "description": "Resource was not found" }));
    Ok(())
}

#[laravel::test]
async fn an_admin_makes_a_project_public_and_outsiders_only_read_it(app: Application) -> laravel::Result<()> {
    Box::pin(makes_public(app)).await
}

async fn makes_public(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let owner = person("Owner").await?;
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    fixtures::member(&org, &owner, "admin").await?;
    let project = fixtures::project(&org, "default").await?;

    // A pull request's build that carries who ran it and on which machine, as a local run does.
    let params: app::domain::builds::CreateParams = serde_json::from_value(json!({
        "commit": "abc", "branch": "feature", "pr_number": 5, "parent_commits": [], "mode": "ci",
        "environment_info": { "user": "ada", "machine": "ada-laptop", "dirty": false },
    }))
    .unwrap();
    let build =
        app::domain::builds::create(&project, &params, None).await.map_err(|_| laravel::Error::msg("create"))?;
    let build =
        app::domain::builds::finalize_shard(build, None, true).await.map_err(|_| laravel::Error::msg("finalize"))?;
    let id = build.id;
    let store = app::storage::BlobStore::current().await?;
    Box::pin(db::transaction(async |_| {
        app::domain::processing::lock(id).await?;
        app::domain::processing::process(Build::find_or_fail(id).await?, &store, "1").await
    }))
    .await?;
    let number = build.number;

    let base = format!("/api/ui/orgs/{}/projects/default", org.slug);
    app.get(&base).await.assert_status(404);

    // Nobody makes it public (sc-12351): not an outsider, and not its owner.
    let outsider = person("Outsider").await?;
    let public = json!({ "public": true });
    let refused =
        app.patch(&base).acting_as(&outsider).header("sec-fetch-site", "same-origin").json(public.clone()).await;
    assert!(refused.status().is_client_error(), "{}", refused.status());
    let owners = app.patch(&base).acting_as(&owner).header("sec-fetch-site", "same-origin").json(public.clone()).await;
    owners.assert_status(400);
    // It's public because its repository is: linked, and GitHub says so.
    let pid = project.id;
    db::query!("UPDATE projects SET repository_url = 'https://github.com/acme/default' WHERE id = {pid}")
        .update()
        .await?;
    assert!(app::forge::visibility::follow_repository(pid, true).await?);
    assert_eq!(app.get(&base).acting_as(&owner).await.json()["public"], true);
    // And it can't be made private while its repository is public.
    let private = app
        .patch(&base)
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "public": false }))
        .await;
    private.assert_status(400);
    // Naming the state it's in already changes nothing.
    app.patch(&base).acting_as(&owner).header("sec-fetch-site", "same-origin").json(public).await.assert_ok();

    // Signed out: builds and the pull request page, but no tokens and no laptop details.
    let seen = app.get(&base).await.json().clone();
    assert_eq!(seen["member"], false);
    assert_eq!(seen["tokens"], json!([]));
    let info = &seen["builds"][0]["environment_info"];
    assert!(info.get("user").is_none() && info.get("machine").is_none(), "{info}");
    let shown = app.get(format!("{base}/builds/{number}")).await;
    shown.assert_ok();
    let shown = shown.json().clone();
    assert_eq!(shown["can_review"], false);
    assert!(shown["build"]["environment_info"].get("machine").is_none(), "{shown}");
    app.get(format!("{base}/pulls/5")).await.assert_ok();
    app.get(format!("{base}/pulls/6")).await.assert_status(404);
    let review = app
        .post(format!("{base}/builds/{number}/review"))
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve" }))
        .await;
    assert!(review.status().is_client_error(), "{}", review.status());

    // The owner sees the laptop details.
    let mine = app.get(&base).acting_as(&owner).await.json().clone();
    assert_eq!(mine["member"], true);
    assert_eq!(mine["role"], "admin");
    assert_eq!(mine["builds"][0]["environment_info"]["machine"], "ada-laptop", "{mine}");
    Ok(())
}

/// Read-only members look but don't review, comment or change settings; admins create projects.
#[laravel::test]
async fn read_only_members_look_but_do_not_change(app: Application) -> laravel::Result<()> {
    Box::pin(read_only(app)).await
}

async fn read_only(app: Application) -> laravel::Result<()> {
    let (project, owner, pending) = demo_world().await?;
    let org = Organization::find_or_fail(project.organization_id).await?;
    let bob = person("Bob").await?;
    fixtures::member(&org, &bob, "read").await?;
    let base = "/api/ui/orgs/visualci/projects/demo";

    let r = app.get(base).acting_as(&bob).await;
    r.assert_ok();
    assert_eq!((r.json()["member"].clone(), r.json()["role"].clone()), (json!(true), json!("read")));
    let r = app.patch(base).acting_as(&bob).header("sec-fetch-site", "same-origin").json(json!({ "dpi": 100 })).await;
    r.assert_status(403);
    assert_eq!(
        r.json(),
        json!({ "error": "forbidden", "description": "only an admin of the organization can change a project's settings" })
    );
    let r = app
        .post(format!("{base}/builds/{}/review", pending.number))
        .acting_as(&bob)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve" }))
        .await;
    r.assert_status(403);
    assert!(r.text().contains("only a member (not read-only)"), "{}", r.text());
    let build = app.get(format!("{base}/builds/{}", pending.number)).acting_as(&bob).await.json().clone();
    assert_eq!(build["can_review"], false);
    let pid = build["snapshots"][0]["id"].as_str().unwrap().to_string();
    let r = app
        .post(format!("{base}/builds/{}/snapshots/{pid}/comments", pending.number))
        .acting_as(&bob)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "body": "Is this meant?" }))
        .await;
    r.assert_status(403);

    // Creating a project: admins only, with today's slug rules.
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&bob)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "docs", "name": "Docs" }))
        .await;
    r.assert_status(403);
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "Not OK", "name": "Docs" }))
        .await;
    r.assert_status(400);
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "docs", "name": "Docs" }))
        .await;
    r.assert_ok();
    assert_eq!(r.json(), json!({ "slug": "docs" }));
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "docs", "name": "Docs again" }))
        .await;
    r.assert_status(400);
    assert_eq!(r.json(), json!({ "error": "Bad Request", "description": "that name is taken" }));
    // An admin's settings change, and a repository link waits for the forge port.
    let r = app.patch(base).acting_as(&owner).header("sec-fetch-site", "same-origin").json(json!({ "dpi": 150 })).await;
    r.assert_ok();
    assert_eq!(r.json()["dpi"], 150);
    let r = app
        .patch(base)
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "repository_url": "https://example.com/a/b" }))
        .await;
    r.assert_status(400);
    assert!(r.text().contains("isn't a repository URL VisualCI knows"), "{}", r.text());

    Ok(())
}

/// A member reviews, comments, edits, resolves and deletes; the build page shows who reviewed and how.
#[laravel::test]
async fn a_member_reviews_and_comments(app: Application) -> laravel::Result<()> {
    Box::pin(reviews_and_comments(app)).await
}

async fn reviews_and_comments(app: Application) -> laravel::Result<()> {
    let (_, owner, pending) = demo_world().await?;
    let base = "/api/ui/orgs/visualci/projects/demo";
    let build = app.get(format!("{base}/builds/{}", pending.number)).acting_as(&owner).await.json().clone();
    assert_eq!(build["can_review"], true);
    let changed: Vec<&Value> =
        build["snapshots"].as_array().unwrap().iter().filter(|s| s["state"] == "changed").collect();
    let pid = changed[0]["id"].as_str().unwrap().to_string();
    let snapshot_url = format!("{base}/builds/{}/snapshots/{pid}", pending.number);

    // A thread on the snapshot, a reply, an edit; resolving and reopening it.
    let r = app
        .post(format!("{snapshot_url}/comments"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "body": "Is the new colour meant?", "anchor": { "kind": "point", "x": 10, "y": 12 } }))
        .await;
    r.assert_ok();
    let threads = r.json()["threads"].clone();
    let thread = threads[0]["id"].as_str().unwrap().to_string();
    let comment = threads[0]["comments"][0]["id"].as_str().unwrap().to_string();
    let r = app
        .post(format!("{snapshot_url}/comments"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "thread": thread, "body": "Yes." }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["threads"][0]["comments"].as_array().map(Vec::len), Some(2));
    let r = app
        .patch(format!("{base}/comments/{comment}"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "body": "Is the new green meant?" }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["body"], "Is the new green meant?");
    // An open thread blocks approving its snapshot.
    let r = app
        .post(format!("{base}/builds/{}/review", pending.number))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve" }))
        .await;
    r.assert_status(400);
    let r = app
        .post(format!("{base}/threads/{thread}/resolve"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "resolved": true }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["resolved"], true);
    let shown = app.get(&snapshot_url).acting_as(&owner).await.json().clone();
    assert_eq!(shown["threads"][0]["resolved"], true, "resolved threads show, folded: {shown}");

    // Now it approves, and the build page says who reviewed it and why.
    let r = app
        .post(format!("{base}/builds/{}/review", pending.number))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "action": "approve", "note": "The new header, as asked" }))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["review_state"], "approved", "{}", r.text());
    let build = app.get(format!("{base}/builds/{}", pending.number)).acting_as(&owner).await.json().clone();
    let review = &build["reviews"][0];
    assert_eq!(review["action"], "approve", "{build}");
    assert_eq!(review["source"], "web");
    assert_eq!(review["note"], "The new header, as asked");
    assert_eq!(review["user"]["name"], "VisualCI demo");

    // Deleting the comment leaves the reply's thread.
    let r = app
        .delete(format!("{base}/comments/{comment}"))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .await;
    r.assert_ok();
    assert_eq!(r.json()["thread_deleted"], false);
    Ok(())
}

/// The GitHub App set up.
fn forges() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_GITHUB_APP_ID", "1")
        .with_env("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key())
        .create()
}

/// GitHub's answers for acme/web: the App installed (7), and the person's role on it.
fn github(role: &str) -> laravel::http::client::HttpFake {
    use laravel::http::client;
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
        .with("api.github.com/repos/acme/web", json!({ "id": 42, "private": false, "license": { "spdx_id": "MIT" } }))
}

/// Ada (GitHub 1001), admin of `acme` and its project `web`.
async fn ada_and_web() -> laravel::Result<(User, Project)> {
    let ada = person("Ada").await?;
    let id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    Ok((ada, fixtures::project(&org, "web").await?))
}

/// The settings page links a repository as the forge allows: an admin of the organization who maintains it on GitHub;
/// a writer is refused in today's words, a repository linked in another organization is refused until `move_link`, and
/// a read-only member never gets as far as the forge.
#[laravel::test(app = forges)]
async fn the_settings_page_links_a_repository_as_the_forge_allows(app: Application) -> laravel::Result<()> {
    Box::pin(settings_page_links(app)).await
}

async fn settings_page_links(app: Application) -> laravel::Result<()> {
    let (ada, _) = ada_and_web().await?;
    let base = "/api/ui/orgs/acme/projects/web";
    let link = |m: bool| json!({ "repository_url": "https://github.com/acme/web", "move_link": m });

    let reader = person("Reader").await?;
    let acme = Organization::query().filter(Organization::slug.eq("acme")).first().await?.unwrap();
    fixtures::member(&acme, &reader, "read").await?;
    let r = app.patch(base).acting_as(&reader).header("sec-fetch-site", "same-origin").json(link(false)).await;
    r.assert_status(403);

    {
        let _github = github("write");
        let r = app.patch(base).acting_as(&ada).header("sec-fetch-site", "same-origin").json(link(false)).await;
        r.assert_status(400);
        assert!(
            r.text().contains("only an admin or maintainer of acme/web on GitHub can link it (you're write)"),
            "{}",
            r.text()
        );
    }
    let r = app
        .patch(base)
        .acting_as(&ada)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "repository_url": "https://example.com/a/b" }))
        .await;
    r.assert_status(400);
    assert!(r.text().contains("isn't a repository URL VisualCI knows"), "{}", r.text());

    // Linked in another organization: refused, naming it, until the link is moved.
    let other = fixtures::organization("other").await?;
    let theirs = fixtures::project(&other, "site").await?;
    let theirs_id = theirs.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '42', \
           forge_installation = '7' WHERE id = {theirs_id}"
    )
    .update()
    .await?;
    let _github = github("admin");
    let r = app.patch(base).acting_as(&ada).header("sec-fetch-site", "same-origin").json(link(false)).await;
    r.assert_status(400);
    assert!(r.text().contains("acme/web is linked to other (other) on VisualCI"), "{}", r.text());
    let r = app.patch(base).acting_as(&ada).header("sec-fetch-site", "same-origin").json(link(true)).await;
    r.assert_ok();
    assert_eq!(r.json()["repository_url"], "https://github.com/acme/web", "{}", r.text());
    assert_eq!(r.json()["forge"], "github");
    assert_eq!(r.json()["forge_app_installed"], true);
    assert!(Project::find_or_fail(theirs_id).await?.repository_url.is_none(), "moved from the other organization");
    Ok(())
}

/// A concurrent create with the same slug answers today's "that name is taken", never a 500; a page position the
/// snapshot doesn't have is a 404.
#[laravel::test]
async fn a_taken_slug_and_a_missing_page_answer_as_today(app: Application) -> laravel::Result<()> {
    Box::pin(taken_and_missing(app)).await
}

async fn taken_and_missing(app: Application) -> laravel::Result<()> {
    let (_, owner, pending) = demo_world().await?;
    let demo = Organization::query().filter(Organization::slug.eq(demo::ORG)).first().await?.unwrap();
    // The race, as the unique index sees it: a project made between the check and the insert.
    db::query!("CREATE OR REPLACE FUNCTION ui_test_race() RETURNS trigger AS $$ BEGIN \
        INSERT INTO projects (pid, organization_id, slug, name, created_at, updated_at) \
        VALUES (gen_random_uuid(), NEW.organization_id, NEW.slug, 'first', now(), now()); RETURN NEW; END $$ LANGUAGE plpgsql")
    .statement()
    .await?;
    db::query!(
        "CREATE TRIGGER ui_test_race BEFORE INSERT ON projects FOR EACH ROW WHEN (NEW.name = 'racing') \
        EXECUTE FUNCTION ui_test_race()"
    )
    .statement()
    .await?;
    let refused = app::domain::projects::create(demo.id, "raced", "racing").await?;
    assert_eq!(refused.unwrap_err(), app::domain::projects::Refused::Taken);
    let r = app
        .post("/api/ui/orgs/visualci/projects")
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .json(json!({ "slug": "raced2", "name": "racing" }))
        .await;
    r.assert_status(400);
    assert_eq!(r.json(), json!({ "error": "Bad Request", "description": "that name is taken" }));

    let base = "/api/ui/orgs/visualci/projects/demo";
    let build = app.get(format!("{base}/builds/{}", pending.number)).acting_as(&owner).await.json().clone();
    let changed = build["snapshots"].as_array().unwrap().iter().find(|s| s["state"] == "changed").unwrap().clone();
    let pid = changed["id"].as_str().unwrap();
    let r = app
        .post(format!("{base}/builds/{}/snapshots/{pid}/pages/99/variant", pending.number))
        .acting_as(&owner)
        .header("sec-fetch-site", "same-origin")
        .await;
    r.assert_status(404);
    Ok(())
}

/// A project page's `has_documents` (the PDFs tab): true once any of its builds had a document, and another project's
/// documents don't count. It's asked from the project's builds through `snapshots_documents_by_build`, never by reading
/// every snapshot (sc-11292).
#[laravel::test]
async fn a_project_has_documents_once_one_of_its_builds_had_one(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let admin = person("Admin").await?;
    fixtures::member(&org, &admin, "admin").await?;
    let (shots, pdfs) = (fixtures::project(&org, "shots").await?, fixtures::project(&org, "pdfs").await?);
    for (project, kinds) in [(&shots, ["image", "text"]), (&pdfs, ["image", "document"])] {
        let id = project.id;
        let build: i64 = db::query!(
            "INSERT INTO builds (pid, project_id, number, commit_sha, branch, created_at, updated_at) \
             VALUES (gen_random_uuid(), {id}, 1, 'abc', 'main', now(), now()) RETURNING id"
        )
        .scalar()
        .await?
        .expect("the build");
        for kind in kinds {
            db::query!(
                "INSERT INTO snapshots (pid, build_id, name, kind, source_fingerprint, created_at, updated_at) \
                 VALUES (gen_random_uuid(), {build}, {kind}, {kind}, '', now(), now())"
            )
            .update()
            .await?;
        }
    }
    let has = |slug: &'static str| {
        let url = format!("/api/ui/orgs/{}/projects/{slug}", org.slug);
        let request = app.get(url).acting_as(&admin);
        async move { request.await.json()["has_documents"].clone() }
    };
    assert_eq!(has("pdfs").await, json!(true));
    assert_eq!(has("shots").await, json!(false), "the other project's document isn't this one's");
    // The index the check probes is there
    let indexed: Option<bool> =
        db::query!("SELECT indisvalid FROM pg_index WHERE indexrelid = 'snapshots_documents_by_build'::regclass")
            .scalar()
            .await?;
    assert_eq!(indexed, Some(true));
    Ok(())
}

/// JSON answers over 1 KB leave the app gzipped when the client takes gzip, as Cloudflare does: a big project's answer
/// crossed to Cloudflare at 216 KB, where gzipped it's 10 KB (sc-11292). Small answers and the HTML shell go as they
/// were, and so does everything for a client that doesn't ask.
#[laravel::test]
async fn big_json_answers_leave_the_app_gzipped(app: Application) -> laravel::Result<()> {
    demo_world().await?;
    let project = "/api/ui/orgs/visualci/projects/demo";
    let gzipped = app.get(project).header("accept-encoding", "gzip").await;
    gzipped.assert_ok();
    assert_eq!(gzipped.header("content-encoding"), Some("gzip"));
    assert!(gzipped.header("server-timing").is_some(), "the timings are still sent");
    let plain = app.get(project).await;
    assert_eq!(plain.header("content-encoding"), None);
    assert!(plain.text().len() > 1024, "the answer is big enough to compress: {}", plain.text().len());
    // A small answer, and the app's HTML shell
    let small = app.get("/api/ui/me").header("accept", "application/json").header("accept-encoding", "gzip").await;
    assert_eq!((small.status().as_u16(), small.header("content-encoding")), (401, None));
    let shell = app.get("/visualci/demo").header("accept-encoding", "gzip").await;
    assert_eq!(shell.header("content-encoding"), None, "{:?}", shell.header("content-type"));
    Ok(())
}

/// What a project makes public is its own read, for members (the Settings tab), and no longer part of the project's
/// read: a big gallery's list was 158 KB of JSON on every view of a project or build page (sc-11292).
#[laravel::test]
async fn the_public_list_is_a_read_of_its_own_for_members(app: Application) -> laravel::Result<()> {
    let (_, owner, _) = demo_world().await?;
    let base = "/api/ui/orgs/visualci/projects/demo";
    let project = app.get(base).acting_as(&owner).await;
    project.assert_ok();
    assert!(project.json().get("gallery").is_none(), "the project's read leaves the list out");
    let list = app.get(format!("{base}/gallery")).acting_as(&owner).await;
    list.assert_ok();
    assert!(list.json().get("enabled").is_some(), "{}", list.json());
    // Someone outside the organization, signed in or not, doesn't get it, though the project is public
    app.get(format!("{base}/gallery")).header("accept", "application/json").await.assert_status(401);
    let outsider = person("Outsider").await?;
    let refused = app.get(format!("{base}/gallery")).acting_as(&outsider).await;
    assert!(refused.status().is_client_error(), "{}", refused.status());
    Ok(())
}
