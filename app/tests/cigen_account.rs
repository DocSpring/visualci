//! cigen's pass store on the account page (sc-9205, `domain::cigen_account`): who sees and manages an owner's passes,
//! trusted refs, purges, "why did this run?" and the history behind it. Each test uses repository and owner ids of
//! its own, so tests share nothing.

use crate::cigen_support::{
    JWKS_URL, Repo, installed, key, pull_request, push_main, repo, token, without_our_installation,
};
use crate::github_key::jwks;
use app::models::User;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

/// A person signed in with GitHub account `github_id`.
async fn person(github_id: i64, name: &str) -> laravel::Result<User> {
    let user = create!(User {
        pid: laravel::str::uuid7(),
        name: name.to_string(),
        email: format!("{}@example.com", laravel::str::uuid7().simple()),
        staff: false
    })
    .await?;
    let (id, forge_id, login) = (user.id, github_id.to_string(), name.to_lowercase());
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'github', '', {forge_id}, {login}, now(), now())"
    )
    .update()
    .await?;
    Ok(user)
}

/// The VisualCI organization `repo`'s owner's installation is set up for, with `people` in it at their roles.
async fn organization(repo: Repo, people: &[(&User, &str)]) -> laravel::Result<()> {
    let slug = format!("o{}", laravel::str::uuid7().simple());
    let org: i64 = db::query!(
        "INSERT INTO organizations (pid, slug, name, created_at, updated_at) \
         VALUES (gen_random_uuid(), {slug}, 'Acme', now(), now()) RETURNING id"
    )
    .scalar()
    .await?
    .expect("an organization");
    let installation = repo.installation.to_string();
    db::query!("UPDATE github_installations SET organization_id = {org} WHERE installation_id = {installation}")
        .update()
        .await?;
    for (user, role) in people {
        let (user_id, role) = (user.id, *role);
        db::query!(
            "INSERT INTO memberships (organization_id, user_id, role, source) VALUES ({org}, {user_id}, {role}, 'created')"
        )
        .update()
        .await?;
    }
    Ok(())
}

async fn record(app: &Application, token: &str, key: &str) {
    let job = key.split('/').nth(3).unwrap();
    app.post("/cigen/v1/record")
        .header("authorization", format!("Bearer {token}"))
        .json(json!({ "key": key, "job": job, "run_url": "https://github.com/acme/site/actions/runs/99" }))
        .await
        .assert_json_path("recorded", json!(true));
}

fn as_person(
    app: &Application,
    user: &User,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> laravel::testing::TestRequest {
    let r = match method {
        "POST" => app.post(path),
        "PUT" => app.put(path),
        _ => app.get(path),
    };
    let r = r.acting_as(user).header("sec-fetch-site", "same-origin").header("accept", "application/json");
    match body {
        Some(b) => r.json(b),
        None => r,
    }
}

async fn owners(app: &Application, user: &User) -> Value {
    let r = as_person(app, user, "GET", "/api/ui/me/cigen", None).await;
    r.assert_ok();
    r.json()["owners"].clone()
}

async fn scopes(r: Repo) -> laravel::Result<Vec<(String, String)>> {
    let id = r.id;
    let rows = db::query!("SELECT scope, key FROM cigen_passes WHERE repository_id = {id} ORDER BY key, scope")
        .select()
        .await?;
    rows.iter().map(|r| Ok((r.try_get("scope")?, r.try_get("key")?))).collect()
}

#[laravel::test(app = without_our_installation)]
async fn a_person_manages_their_own_account_s_passes_and_nobody_else_sees_them(
    app: Application,
) -> laravel::Result<()> {
    let r = repo();
    let _github = laravel::http::client::fake().with(JWKS_URL, jwks()).prevent_stray_requests();
    let (owner, stranger) = (person(r.owner, "Ada").await?, person(r.owner + 1, "Eve").await?);
    let menu = |u: &User| as_person(&app, u, "GET", "/api/ui/me", None);
    assert_eq!(menu(&owner).await.json()["cigen_passes"], json!(false));
    record(&app, &token(r, "push", "refs/heads/feature"), &key("test", 1)).await;
    let list = owners(&app, &owner).await;
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{list}");
    assert_eq!(list[0]["id"], json!(r.owner.to_string()));
    assert_eq!(
        (&list[0]["manage"], &list[0]["passes"], &list[0]["recorded_today"]),
        (&json!(true), &json!(1), &json!(1))
    );
    let repository = &list[0]["repositories"][0];
    assert_eq!(
        (&repository["name"], &repository["passes"], &repository["trusted"]),
        (&json!("acme/site"), &json!(1), &json!(0))
    );
    assert_eq!(menu(&owner).await.json()["cigen_passes"], json!(true));
    // Someone else sees no owner, and each of its routes answers 404
    assert_eq!(owners(&app, &stranger).await, json!([]));
    assert_eq!(menu(&stranger).await.json()["cigen_passes"], json!(false));
    let base = format!("/api/ui/me/cigen/{}", r.owner);
    as_person(&app, &stranger, "GET", &format!("{base}/repositories/{}/passes", r.id), None).await.assert_status(404);
    as_person(&app, &stranger, "POST", &format!("{base}/purge"), Some(json!({}))).await.assert_status(404);
    assert_eq!(scopes(r).await?.len(), 1, "nothing purged");
    Ok(())
}

#[laravel::test(app = without_our_installation)]
async fn a_trusted_ref_makes_a_private_repository_s_pushes_trusted(app: Application) -> laravel::Result<()> {
    let r = repo();
    // No installation sees the repository, so VisualCI can't read its default branch
    let _github = laravel::http::client::fake().with(JWKS_URL, jwks()).prevent_stray_requests();
    let owner = person(r.owner, "Ada").await?;
    record(&app, &push_main(r), &key("test", 1)).await;
    assert_eq!(scopes(r).await?, vec![("refs/heads/main".into(), key("test", 1))]);
    let path = format!("/api/ui/me/cigen/{}/repositories/{}/trusted-refs", r.owner, r.id);
    let set = as_person(&app, &owner, "PUT", &path, Some(json!({ "patterns": ["main", "release/*"] }))).await;
    set.assert_ok();
    assert_eq!(set.json()["trusted_refs"], json!(["main", "release/*"]));
    as_person(&app, &owner, "PUT", &path, Some(json!({ "patterns": ["*"] }))).await.assert_status(422);
    record(&app, &push_main(r), &key("test", 2)).await;
    record(&app, &token(r, "push", "refs/heads/release/2.1"), &key("test", 3)).await;
    // A pull request into a trusted branch still records in its own ref's scope
    record(&app, &pull_request(r, 4), &key("test", 4)).await;
    assert_eq!(
        scopes(r).await?,
        vec![
            ("refs/heads/main".into(), key("test", 1)),
            ("trusted".into(), key("test", 2)),
            ("trusted".into(), key("test", 3)),
            ("refs/pull/4/merge".into(), key("test", 4)),
        ]
    );
    let list = owners(&app, &owner).await;
    assert_eq!(list[0]["repositories"][0]["trusted_refs"], json!(["main", "release/*"]));
    Ok(())
}

#[laravel::test(app = without_our_installation)]
async fn another_owner_s_trusted_refs_don_t_count(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = laravel::http::client::fake().with(JWKS_URL, jwks()).prevent_stray_requests();
    let (id, other) = (r.id, r.owner + 7);
    // Listed by the repository's earlier owner, before it moved to `r.owner`
    db::query!("INSERT INTO cigen_trusted_refs (owner_id, repository_id, pattern) VALUES ({other}, {id}, 'main')")
        .update()
        .await?;
    record(&app, &push_main(r), &key("test", 1)).await;
    assert_eq!(scopes(r).await?, vec![("refs/heads/main".into(), key("test", 1))]);
    Ok(())
}

#[laravel::test(app = without_our_installation)]
async fn an_organization_s_admins_manage_its_passes_and_its_members_see_them(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = installed(r, true).await?;
    let (admin, member) = (person(r.owner + 1, "Ada").await?, person(r.owner + 2, "Bob").await?);
    organization(r, &[(&admin, "admin"), (&member, "member")]).await?;
    record(&app, &push_main(r), &key("test", 1)).await;
    let seen = owners(&app, &member).await;
    assert_eq!(
        (&seen[0]["login"], &seen[0]["kind"], &seen[0]["manage"]),
        (&json!("acme"), &json!("Organization"), &json!(false))
    );
    let base = format!("/api/ui/me/cigen/{}", r.owner);
    as_person(&app, &member, "GET", &format!("{base}/repositories/{}/passes", r.id), None).await.assert_ok();
    let refused = as_person(&app, &member, "POST", &format!("{base}/purge"), Some(json!({}))).await;
    refused.assert_status(403);
    assert!(refused.text().contains("only acme's admins can purge passes"), "{}", refused.text());
    let path = format!("{base}/repositories/{}/trusted-refs", r.id);
    as_person(&app, &member, "PUT", &path, Some(json!({ "patterns": ["main"] }))).await.assert_status(403);
    assert_eq!(owners(&app, &admin).await[0]["manage"], json!(true));
    let purged = as_person(&app, &admin, "POST", &format!("{base}/purge"), Some(json!({}))).await;
    purged.assert_ok();
    assert_eq!(purged.json()["purged"], json!(1));
    // The App removed: nobody reaches the organization's passes through it any more
    record(&app, &push_main(r), &key("test", 2)).await;
    let installation = r.installation.to_string();
    db::query!("UPDATE github_installations SET deleted_at = now() WHERE installation_id = {installation}")
        .update()
        .await?;
    assert_eq!(owners(&app, &admin).await, json!([]));
    as_person(&app, &admin, "POST", &format!("{base}/purge"), Some(json!({}))).await.assert_status(404);
    Ok(())
}

#[laravel::test(app = without_our_installation)]
async fn a_purge_by_job_takes_every_matrix_entry_and_is_logged(app: Application) -> laravel::Result<()> {
    let (r, elsewhere) = (repo(), repo());
    let _github = laravel::http::client::fake().with(JWKS_URL, jwks()).prevent_stray_requests();
    let owner = person(r.owner, "Ada").await?;
    for k in [key("test", 1), key("test", 2), key("lint", 3)] {
        record(&app, &push_main(r), &k).await;
    }
    // Another owner's pass with the same job
    record(&app, &push_main(elsewhere), &key("test", 1)).await;
    let purge =
        |body: Value| as_person(&app, &owner, "POST", &format!("/api/ui/me/cigen/{}/purge", r.owner), Some(body));
    purge(json!({ "job": "test" })).await.assert_status(422);
    purge(json!({ "repository_id": elsewhere.id.to_string() })).await.assert_status(404);
    let done = purge(json!({ "repository_id": r.id.to_string(), "job": "test" })).await;
    done.assert_ok();
    assert_eq!(done.json()["purged"], json!(2));
    assert_eq!(scopes(r).await?, vec![("refs/heads/main".into(), key("lint", 3))]);
    assert_eq!(scopes(elsewhere).await?.len(), 1, "another owner's pass stays");
    let why = as_person(
        &app,
        &owner,
        "GET",
        &format!("/api/ui/me/cigen/{}/repositories/{}/why?key={}", r.owner, r.id, key("test", 1)),
        None,
    )
    .await;
    why.assert_ok();
    let w = why.json();
    assert_eq!(w["passes"], json!([]));
    let kinds: Vec<(&str, &str)> = w["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["by"].as_str().unwrap_or("")))
        .collect();
    assert_eq!(kinds, vec![("purged", "Ada"), ("recorded", "")]);
    // By key prefix
    let done = purge(json!({ "repository_id": r.id.to_string(), "prefix": "cigen/1/0/lint/" })).await;
    assert_eq!(done.json()["purged"], json!(1));
    assert_eq!(scopes(r).await?, vec![]);
    Ok(())
}

#[laravel::test(app = without_our_installation)]
async fn why_names_the_job_s_newest_pass_when_its_inputs_changed(app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = laravel::http::client::fake().with(JWKS_URL, jwks()).prevent_stray_requests();
    let owner = person(r.owner, "Ada").await?;
    let path = format!("/api/ui/me/cigen/{}/repositories/{}/trusted-refs", r.owner, r.id);
    record(&app, &token(r, "push", "refs/heads/feature"), &key("test", 9)).await;
    as_person(&app, &owner, "PUT", &path, Some(json!({ "patterns": ["main"] }))).await.assert_ok();
    record(&app, &push_main(r), &key("test", 1)).await;
    let ask = |k: &str| {
        as_person(&app, &owner, "GET", &format!("/api/ui/me/cigen/{}/repositories/{}/why?key={k}", r.owner, r.id), None)
    };
    let w = ask(&key("test", 2)).await.json();
    assert_eq!((&w["passes"], &w["events"]), (&json!([]), &json!([])));
    assert_eq!(w["newest_of_job"]["key"], json!(key("test", 1)));
    // A live pass answers for itself
    let w = ask(&key("test", 1)).await.json();
    assert_eq!(w["passes"][0]["trusted"], json!(true));
    ask("not-a-key").await.assert_status(422);
    Ok(())
}

#[laravel::test(app = without_our_installation)]
async fn expiry_is_logged_and_the_history_goes_after_thirty_days(_app: Application) -> laravel::Result<()> {
    let r = repo();
    let _github = laravel::http::client::fake().with(JWKS_URL, jwks()).prevent_stray_requests();
    record(&_app, &push_main(r), &key("test", 1)).await;
    let id = r.id;
    db::query!("UPDATE cigen_passes SET last_hit_at = now() - interval '31 days' WHERE repository_id = {id}")
        .update()
        .await?;
    app::domain::cigen_store::expire().await?;
    let kinds = || async move {
        db::query!("SELECT kind FROM cigen_pass_events WHERE repository_id = {id} ORDER BY id")
            .select()
            .await
            .map(|rows| rows.iter().map(|r| r.try_get::<String>("kind").unwrap()).collect::<Vec<_>>())
    };
    assert_eq!(kinds().await?, vec!["recorded".to_string(), "expired".to_string()]);
    db::query!("UPDATE cigen_pass_events SET at = now() - interval '31 days' WHERE repository_id = {id}")
        .update()
        .await?;
    app::domain::cigen_store::expire().await?;
    assert_eq!(kinds().await?, Vec::<String>::new());
    Ok(())
}
