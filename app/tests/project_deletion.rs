//! Deleting a project (`domain::project_deletion`): only admins may; it's hidden everywhere at once (pages, lists,
//! tokens, uploads); its slug is free for a new project; staff restore it unless the slug was taken; the purge 7 days
//! later removes its rows and blob objects but not a blob another project uses; credits it used stay counted; a check
//! waiting for review completes as neutral.

use app::domain::{credits, project_deletion};
use app::models::{Blob, Build, Organization, Project, Snapshot, User};
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn person(name: &str) -> laravel::Result<User> {
    let email = format!("{}@example.com", laravel::str::uuid7());
    create!(User { pid: laravel::str::uuid7(), name: name, email: email, staff: false }).await
}

/// An organization with an admin and a member, and its project `web` with a CI token.
struct World {
    org: Organization,
    project: Project,
    admin: User,
    member: User,
    token: String,
}

async fn world() -> laravel::Result<World> {
    let org = fixtures::organization(&format!("org-{}", &laravel::str::uuid7().simple().to_string()[24..])).await?;
    let project = fixtures::project(&org, "web").await?;
    let admin = person("Admin").await?;
    let member = person("Member").await?;
    fixtures::member(&org, &admin, "admin").await?;
    fixtures::member(&org, &member, "member").await?;
    let token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, project_id) = (app::models::token_hash(&token), project.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({project_id}, 'CI', {hash}, 'vci_ab', now(), now())"
    )
    .insert()
    .await?;
    Ok(World { org, project, admin, member, token })
}

fn path(w: &World) -> String {
    format!("/api/ui/orgs/{}/projects/{}", w.org.slug, w.project.slug)
}

async fn delete_as(app: &Application, user: &User, path: &str, confirm: &str) -> laravel::testing::TestResponse {
    app.delete(path)
        .acting_as(user)
        .header("sec-fetch-site", "same-origin")
        .header("accept", "application/json")
        .json(json!({ "confirm": confirm }))
        .await
}

fn png(rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(8, 6, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A finished build of one image with the project token; its image is uploaded to the store.
async fn build(app: &Application, token: &str, branch: &str, rgb: [u8; 3]) -> Build {
    Box::pin(build_inner(app, token, branch, rgb)).await
}

async fn build_inner(app: &Application, token: &str, branch: &str, rgb: [u8; 3]) -> Build {
    let auth = format!("Bearer {token}");
    let created = app
        .post("/api/v1/builds")
        .header("authorization", &auth)
        .json(json!({ "commit": &visualci_core::sha256_hex(branch.as_bytes())[..40], "branch": branch, "parent_commits": [] }))
        .await;
    created.assert_ok();
    let id = created.json()["id"].as_str().unwrap().to_string();
    let bytes = png(rgb);
    let sha = visualci_core::sha256_hex(&bytes);
    let registered = app
        .post(format!("/api/v1/builds/{id}/snapshots"))
        .header("authorization", &auth)
        .json(json!({ "snapshots": [{
            "name": "web/home", "kind": "image", "sha256": sha, "size": bytes.len(), "content_type": "image/png",
            "fingerprint": visualci_core::image_hash::fingerprint_bytes(&bytes).unwrap(),
        }]}))
        .await;
    registered.assert_ok();
    if let Some(url) = registered.json()["snapshots"][0]["upload_url"].as_str() {
        reqwest::Client::new().put(url).header("content-type", "image/png").body(bytes).send().await.unwrap();
    }
    let done = app.post(format!("/api/v1/builds/{id}/finalize")).header("authorization", &auth).await;
    assert_eq!(done.json()["state"], "completed", "{}", done.text());
    let pid: laravel::str::Uuid = id.parse().unwrap();
    Build::query().filter(Build::pid.eq(pid)).first().await.unwrap().unwrap()
}

async fn blob_of(build: &Build) -> String {
    let snapshot = Snapshot::query().filter(Snapshot::build_id.eq(build.id)).first().await.unwrap().unwrap();
    snapshot.source_blob.expect("the snapshot's blob")
}

/// Move the deletion back past the restore window, and the blobs past the purge's grace.
async fn past_the_window(project_id: i64) -> laravel::Result<()> {
    db::query!("UPDATE projects SET deleted_at = now() - interval '8 days' WHERE id = {project_id}").update().await?;
    db::query!("UPDATE blobs SET updated_at = now() - interval '2 days', created_at = now() - interval '2 days'")
        .update()
        .await?;
    Ok(())
}

#[laravel::test]
async fn only_admins_delete_a_project_with_its_name_typed(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let outsider = person("Outsider").await?;
    delete_as(&app, &outsider, &path(&w), "web").await.assert_status(404);
    delete_as(&app, &w.member, &path(&w), "web").await.assert_status(403);
    delete_as(&app, &w.admin, &path(&w), "not it").await.assert_status(400).assert_see("type the project's name");
    assert!(Project::find_or_fail(w.project.id).await?.deleted_at.is_none(), "refusals delete nothing");

    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok().assert_json_path("deleted", "web");
    let project = Project::find_or_fail(w.project.id).await?;
    assert!(project.deleted_at.is_some());
    assert_eq!(project.deleted_by, Some(w.admin.id));
    // Deleted already: its URL is a 404 like any other.
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_status(404);
    Ok(())
}

#[laravel::test]
async fn a_deleted_project_is_hidden_everywhere_and_its_token_and_uploads_are_refused(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    fixtures::blob_store().await?;
    build(&app, &w.token, "main", [255, 0, 0]).await;
    let personal = app::auth::tokens::make_user_token(w.admin.id, "agent").await?.0;
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();

    // Its page and its builds' pages are 404s, and the organization lists none of it.
    let get = |p: String| app.get(p).acting_as(&w.admin).header("accept", "application/json");
    get(path(&w)).await.assert_status(404);
    get(format!("{}/builds/1", path(&w))).await.assert_status(404);
    let org = get(format!("/api/ui/orgs/{}", w.org.slug)).await;
    org.assert_ok();
    assert_eq!(org.json()["projects"], json!([]), "{}", org.text());
    let visible = app::auth::Principal::User {
        user: Box::new(User::find_or_fail(w.admin.id).await?),
        via: app::auth::Via::Token { token_id: 0, name: "t".into() },
    };
    assert!(visible.project_ids_visible().await?.is_empty());

    // Its token no longer authenticates, so no build or upload gets in; a person's token can't name it either.
    let refused = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {}", w.token))
        .json(json!({ "commit": "a".repeat(40), "branch": "main", "parent_commits": [] }))
        .await;
    refused.assert_status(401);
    assert!(app::auth::Principal::from_token(&w.token).await?.is_none());
    let named = app
        .post("/api/v1/builds")
        .header("authorization", format!("Bearer {personal}"))
        .header("x-visualci-project", format!("{}/web", w.org.slug))
        .json(json!({ "commit": "a".repeat(40), "branch": "main", "parent_commits": [] }))
        .await;
    named.assert_status(404);
    assert_eq!(Build::query().filter(Build::project_id.eq(w.project.id)).count().await?, 1, "no new build");

    // The purge hasn't run: its rows stay for a restore, and /status says how long it has waited, which isn't overdue
    // inside the 7 days (9 Dec 2026: 4.9 days read as a stuck purge).
    let status = app.get("/status").await;
    status.assert_ok();
    assert!(status.json()["oldest_deleted_project_unpurged_seconds"].as_i64().is_some(), "{}", status.text());
    assert_eq!(status.json()["deleted_project_purge_overdue_seconds"], 0, "{}", status.text());
    Ok(())
}

#[laravel::test]
async fn its_slug_is_free_at_once_and_staff_restore_it_unless_the_slug_was_taken(
    app: Application,
) -> laravel::Result<()> {
    let w = world().await?;
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();

    // A new project takes the slug.
    let made = app
        .post(format!("/api/ui/orgs/{}/projects", w.org.slug))
        .acting_as(&w.admin)
        .header("sec-fetch-site", "same-origin")
        .header("accept", "application/json")
        .json(json!({ "slug": "web", "name": "Web again" }))
        .await;
    made.assert_ok();
    let fresh = Project::live()
        .filter(Project::organization_id.eq(w.org.id) & Project::slug.eq("web"))
        .first()
        .await?
        .expect("the new project");
    assert_ne!(fresh.id, w.project.id, "a fresh project, not the deleted one");

    // Restoring is refused while the slug is taken, and works once the new project is renamed.
    let refused = project_deletion::restore(w.org.id, "web").await?;
    assert!(refused.as_ref().is_err_and(|why| why.contains("has the slug web")), "{refused:?}");
    let id = fresh.id;
    db::query!("UPDATE projects SET slug = 'web-2' WHERE id = {id}").update().await?;
    let restored = project_deletion::restore(w.org.id, "web").await?.expect("restored");
    assert_eq!(restored.id, w.project.id);
    assert!(restored.deleted_at.is_none());
    app.get(path(&w)).acting_as(&w.admin).header("accept", "application/json").await.assert_ok();
    assert!(app::auth::Principal::from_token(&w.token).await?.is_some(), "its token works again");

    // A restored project isn't purged, whatever its queued job finds.
    assert!(project_deletion::purge(w.project.id, None).await?.is_none());
    assert!(Project::find(w.project.id).await?.is_some());
    let none = project_deletion::restore(w.org.id, "web").await?;
    assert!(none.is_err(), "nothing deleted to restore: {none:?}");
    Ok(())
}

#[laravel::test]
async fn the_purge_removes_its_rows_and_objects_keeps_shared_blobs_and_usage(app: Application) -> laravel::Result<()> {
    let store = fixtures::blob_store().await?;
    let w = world().await?;
    let other = fixtures::project(&w.org, "docs").await?;
    let other_token = format!("vci_{}", laravel::str::uuid7().simple());
    let (hash, other_id) = (app::models::token_hash(&other_token), other.id);
    db::query!(
        "INSERT INTO project_tokens (project_id, name, token_hash, token_prefix, created_at, updated_at) \
         VALUES ({other_id}, 'CI', {hash}, 'vci_cd', now(), now())"
    )
    .insert()
    .await?;

    // The bucket is shared by every test, and blobs by their bytes: the purge deletes this image's object, so it's a
    // colour no other test uploads (another test's finalize would find its upload gone).
    let unique = laravel::str::uuid7().into_bytes();
    let own = build(&app, &w.token, "main", [unique[13], unique[14], unique[15]]).await;
    let shared = build(&app, &w.token, "feature", [40, 50, 60]).await;
    // The other project sends the same image: one blob, used by both.
    let kept = build(&app, &other_token, "main", [40, 50, 60]).await;
    let (own_sha, shared_sha) = (blob_of(&own).await, blob_of(&shared).await);
    assert_eq!(shared_sha, blob_of(&kept).await);
    assert!(store.exists(&own_sha).await?, "uploaded");

    credits::spend(w.org.id, 7, "build", None, Some(credits::Spender::of(&w.project)), Some(own.id)).await?;
    let used = credits::used_this_month(w.org.id).await?;
    assert!(used >= 7, "{used}");

    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();
    assert_eq!(credits::used_this_month(w.org.id).await?, used, "deleting doesn't take back credits used");
    // Not 7 days yet: nothing goes.
    assert!(project_deletion::purge(w.project.id, Some(&store)).await?.is_none());
    assert!(store.exists(&own_sha).await?);

    past_the_window(w.project.id).await?;
    // A day past its window and not purged: overdue by that day.
    let overdue = app.get("/status").await.json()["deleted_project_purge_overdue_seconds"].as_i64().unwrap_or(-1);
    assert!((86_390..86_500).contains(&overdue), "a day past the 7 days: {overdue}");
    let swept = project_deletion::sweep(Some(&store)).await?;
    assert_eq!(swept, 1);
    assert!(Project::find(w.project.id).await?.is_none(), "the row is gone");
    let project_id = w.project.id;
    let builds: Option<i64> =
        db::query!("SELECT COUNT(*) FROM builds WHERE project_id = {project_id}").scalar().await?;
    assert_eq!(builds, Some(0));
    let tokens: Option<i64> =
        db::query!("SELECT COUNT(*) FROM project_tokens WHERE project_id = {project_id}").scalar().await?;
    assert_eq!(tokens, Some(0));
    assert!(Blob::query().filter(Blob::sha256.eq(own_sha.as_str())).first().await?.is_none(), "its blob row");
    assert!(!store.exists(&own_sha).await?, "its object");
    assert!(Blob::query().filter(Blob::sha256.eq(shared_sha.as_str())).first().await?.is_some(), "shared blob row");
    assert!(store.exists(&shared_sha).await?, "the other project's image stays");
    assert!(Build::find(kept.id).await?.is_some());

    // What it used stays counted, with the organization, after its rows are gone.
    assert_eq!(credits::used_this_month(w.org.id).await?, used, "the purge doesn't take back credits used");
    let status = app.get("/status").await.json().clone();
    assert_eq!(status["oldest_deleted_project_unpurged_seconds"], 0, "{status}");
    assert_eq!(status["deleted_project_purge_overdue_seconds"], 0, "{status}");
    Ok(())
}

#[laravel::test]
async fn a_check_waiting_on_a_deleted_project_completes_as_neutral(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let w = world().await?;
    let b = build(&app, &w.token, "feature", [1, 2, 3]).await;
    let id = b.id;
    db::query!("UPDATE builds SET state = 'processing', conclusion = NULL WHERE id = {id}").update().await?;
    let b = Build::find_or_fail(id).await?;
    let live = app::forge::checks::check_state(&b, &w.project, None);
    assert_eq!(live.0, "in_progress");
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();
    let deleted = Project::find_or_fail(w.project.id).await?;
    let (status, conclusion, title) = app::forge::checks::check_state(&b, &deleted, None);
    assert_eq!(
        (status.as_str(), conclusion.as_deref(), title.as_str()),
        ("completed", Some("neutral"), "Project deleted")
    );
    Ok(())
}

#[laravel::test]
async fn a_project_past_its_restore_window_cant_be_restored(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();
    let id = w.project.id;
    db::query!("UPDATE projects SET deleted_at = now() - interval '7 days 1 minute' WHERE id = {id}").update().await?;
    let refused = project_deletion::restore(w.org.id, "web").await?;
    assert!(refused.as_ref().is_err_and(|why| why.contains("its purge has started")), "{refused:?}");
    assert!(Project::find_or_fail(id).await?.deleted_at.is_some(), "still deleted");
    Ok(())
}

#[laravel::test]
async fn a_restore_clears_a_link_through_an_installation_removed_meanwhile(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let id = w.project.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', \
           repository_id = '4242', forge_installation = '777' WHERE id = {id}"
    )
    .update()
    .await?;
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();
    // Removed on GitHub while the project was deleted: the webhook skipped it.
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, deleted_at) \
         VALUES ('777', '1', 'acme', 'Organization', now())"
    )
    .insert()
    .await?;
    let restored = project_deletion::restore(w.org.id, "web").await?.expect("restored");
    assert_eq!(restored.forge_installation, None, "the dead installation is let go");
    assert_eq!(restored.repository_url.as_deref(), Some("https://github.com/acme/web"), "the repository stays");
    Ok(())
}

/// A deleted project whose repository another project of its organization links now isn't restored beside it: a
/// repository has one project.
#[laravel::test]
async fn a_restore_waits_while_another_project_links_its_repository(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let id = w.project.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '4242' \
         WHERE id = {id}"
    )
    .update()
    .await?;
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();
    let site = fixtures::project(&w.org, "site").await?;
    let site_id = site.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '4242' \
         WHERE id = {site_id}"
    )
    .update()
    .await?;

    let refused = project_deletion::restore(w.org.id, "web").await?.expect_err("refused");
    let expected = format!("its repository is linked to {}/site now, and a repository has one project", w.org.slug);
    assert!(refused.starts_with(&expected), "{refused}");
    Ok(())
}

#[laravel::test]
async fn a_group_naming_a_newer_build_in_another_batch_still_purges(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let id = w.project.id;
    // More builds than one delete batch takes; the oldest build's group names the newest as its source, so the
    // newest goes in the first batch and the oldest in a later one.
    db::query!(
        "INSERT INTO builds (pid, project_id, number, commit_sha, branch, state) \
         SELECT gen_random_uuid(), {id}, n, repeat('a', 40), 'main', 'completed' FROM generate_series(1, 251) n"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO build_groups (build_id, key, hash, snapshot_count, source_build_id) \
         SELECT (SELECT id FROM builds WHERE project_id = {id} AND number = 1), 'web', 'h', 1, \
           (SELECT id FROM builds WHERE project_id = {id} AND number = 251)"
    )
    .insert()
    .await?;
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();
    db::query!("UPDATE projects SET deleted_at = now() - interval '8 days' WHERE id = {id}").update().await?;
    let purged = project_deletion::purge(id, None).await?.expect("purged");
    assert_eq!(purged.builds, 251);
    assert!(Project::find(id).await?.is_none());
    Ok(())
}

#[laravel::test]
async fn a_diff_another_build_just_reused_stays(app: Application) -> laravel::Result<()> {
    let w = world().await?;
    let id = w.project.id;
    db::query!(
        "INSERT INTO builds (pid, project_id, number, commit_sha, branch, state) \
         VALUES (gen_random_uuid(), {id}, 1, repeat('a', 40), 'main', 'completed')"
    )
    .insert()
    .await?;
    // Made two days ago, and found again just now by a build elsewhere that hasn't saved its pages yet.
    let diff: Option<i64> = db::query!(
        "INSERT INTO diffs (base_image, head_image, options_key, changed_pixels, changed_fraction, size_changed, \
           result, created_at, updated_at, used_at) \
         VALUES ('b', 'h', 'k', 1, 0.1, false, '{{}}', now() - interval '2 days', now(), now()) RETURNING id"
    )
    .scalar()
    .await?;
    let diff = diff.expect("a diff");
    db::query!(
        "INSERT INTO snapshots (pid, build_id, name, kind, source_fingerprint) \
         SELECT gen_random_uuid(), id, 'web/home', 'image', 'f' FROM builds WHERE project_id = {id}"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO snapshot_pages (snapshot_id, position, op, state, diff_id) \
         SELECT s.id, 1, 'changed', 'changed', {diff} FROM snapshots s JOIN builds b ON b.id = s.build_id \
         WHERE b.project_id = {id}"
    )
    .insert()
    .await?;
    delete_as(&app, &w.admin, &path(&w), "web").await.assert_ok();
    db::query!("UPDATE projects SET deleted_at = now() - interval '8 days' WHERE id = {id}").update().await?;
    let purged = project_deletion::purge(id, None).await?.expect("purged");
    assert_eq!(purged.diffs, 0, "used just now elsewhere: it stays");
    let left: Option<i64> = db::query!("SELECT COUNT(*) FROM diffs WHERE id = {diff}").scalar().await?;
    assert_eq!(left, Some(1));
    Ok(())
}
