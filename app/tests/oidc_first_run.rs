//! A GitHub Actions run's first upload with its OIDC ID token, before any project is linked to its repository
//! (`forge::oidc_projects`): the project is made in the one organization VisualCI's GitHub App on the repository's
//! owner is set up for, as the repository picker makes one, and only for a run that gets a build. Anything less clear
//! is refused with the next step.

use crate::oidc_builds::{
    exchange, github, github_seeing, github_with, pr_build, pr_claims, push_build, push_claims, refused_with, token,
    with_github,
};
use app::models::{Organization, User};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client::{self, HttpFake};
use laravel::testing::prelude::*;
use serde_json::json;

/// The acme organization, with Ada as its admin (GitHub user 1001, `ada`), and the App's installation 70 on GitHub
/// account 7 set up for it by her.
async fn acme() -> laravel::Result<(Organization, User)> {
    let org = fixtures::organization("acme").await?;
    let ada = fixtures::person("Ada").await?;
    fixtures::member(&org, &ada, "admin").await?;
    let (org_id, ada_id) = (org.id, ada.id);
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id, \
           set_up_by) VALUES ('70', '7', 'acme', 'Organization', {org_id}, {ada_id})"
    )
    .insert()
    .await?;
    Ok((org, ada))
}

/// GitHub as linking acme/site asks it: installation 70 reaches it, and Ada has `role` on it.
fn linking(fake: HttpFake, role: &str) -> HttpFake {
    fake.with("api.github.com/repos/acme/site/installation", json!({ "id": 70 }))
        .with("api.github.com/user/1001", json!({ "id": 1001, "login": "ada" }))
        .with("api.github.com/repos/acme/site/collaborators/ada", client::response().status(204))
        .with("api.github.com/repos/acme/site/collaborators/ada/permission", json!({ "role_name": role }))
        .with(
            "api.github.com/repos/acme/site",
            json!({ "id": 42, "full_name": "acme/site", "private": true, "license": null, "owner": { "id": 7 } }),
        )
}

/// Every live project: its organization, slug, repository id, installation and linker.
async fn projects() -> laravel::Result<Vec<(i64, String, Option<String>, Option<String>, Option<i64>)>> {
    let rows = db::query!(
        "SELECT organization_id, slug, repository_id, forge_installation, linked_by FROM projects \
         WHERE deleted_at IS NULL ORDER BY id"
    )
    .select()
    .await?;
    rows.iter()
        .map(|r| {
            Ok((
                r.try_get("organization_id")?,
                r.try_get("slug")?,
                r.try_get("repository_id")?,
                r.try_get("forge_installation")?,
                r.try_get("linked_by")?,
            ))
        })
        .collect()
}

#[laravel::test(app = with_github)]
async fn a_first_run_makes_its_project_as_the_picker_would(app: Application) -> laravel::Result<()> {
    let (org, ada) = acme().await?;
    let _github = linking(github(), "maintain");
    let answer = exchange(&app, &token(&push_claims()), push_build()).await;
    answer.assert_ok();
    let made = vec![(org.id, "site".to_string(), Some("42".to_string()), Some("70".to_string()), Some(ada.id))];
    assert_eq!(projects().await?, made);
    let pid = answer.json()["id"].as_str().expect("the build").to_string();
    let in_project: Option<String> =
        db::query!("SELECT p.slug FROM builds b JOIN projects p ON p.id = b.project_id WHERE b.pid::text = {pid}")
            .scalar()
            .await?;
    assert_eq!(in_project.as_deref(), Some("site"));
    // The next run (a pull request from the repository itself) builds in the same project
    let mut next = pr_claims();
    next["run_id"] = json!("100");
    exchange(&app, &token(&next), pr_build()).await.assert_ok();
    assert_eq!(projects().await?, made);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn a_first_run_that_isnt_clear_is_refused_with_the_next_step(app: Application) -> laravel::Result<()> {
    let push = || async { exchange(&app, &token(&push_claims()), push_build()).await };
    let seen = linking(github(), "maintain");
    // The App isn't installed on the repository's owner
    refused_with(&push().await, 403, "isn't installed on its owner: install it at https://github.com/apps/");
    let (org, ada) = acme().await?;
    let (org_id, ada_id) = (org.id, ada.id);
    // Installed, but not set up for an organization
    db::query!("UPDATE github_installations SET organization_id = NULL").update().await?;
    refused_with(&push().await, 403, "isn't set up for a VisualCI organization");
    db::query!("UPDATE github_installations SET organization_id = {org_id}").update().await?;
    // Two organizations use the App on the account: each one's picker
    let other = fixtures::organization("acme-two").await?.id;
    db::query!(
        "INSERT INTO github_installations (installation_id, account_id, account_login, account_type, organization_id) \
         VALUES ('71', '7', 'acme', 'Organization', {other})"
    )
    .insert()
    .await?;
    let several = push().await;
    refused_with(&several, 403, "several VisualCI organizations");
    refused_with(&several, 403, "/acme/repositories?installation=70&q=site");
    refused_with(&several, 403, "/acme-two/repositories?installation=71&q=site");
    db::query!("DELETE FROM github_installations WHERE installation_id = '71'").delete().await?;
    // The installation can't see the repository (it was granted a selection without it)
    drop(seen);
    let unseen = linking(github_seeing(client::response().status(404), 42), "maintain");
    refused_with(&push().await, 403, "can't see it: add it to the App's repositories at https://github.com/");
    drop(unseen);
    laravel::cache::forget("oidc-github:70:/repositories/42").await?;
    let _github = linking(github(), "write");
    // No admin has signed in with GitHub
    db::query!("DELETE FROM identities WHERE user_id = {ada_id}").delete().await?;
    refused_with(&push().await, 403, "no admin of acme who maintains it on GitHub has signed in");
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({ada_id}, 'github', '', '1001', 'ada', now(), now())"
    )
    .insert()
    .await?;
    // The refusal is remembered for a while: every job of every run asks
    refused_with(&push().await, 403, "no admin of acme who maintains it");
    laravel::cache::forget("oidc-first-run:42").await?;
    // The admin who signed in can only write to it on GitHub
    refused_with(&push().await, 403, "only an admin or maintainer of acme/site on GitHub can link it");
    assert_eq!(projects().await?, vec![]);
    Ok(())
}

#[laravel::test(app = with_github)]
async fn runs_a_fork_or_an_outsider_can_start_make_no_project(app: Application) -> laravel::Result<()> {
    acme().await?;
    let _github = linking(github_with(777), "maintain");
    refused_with(&exchange(&app, &token(&pr_claims()), pr_build()).await, 403, "comes from a fork");
    for event in ["pull_request_target", "issue_comment"] {
        let mut c = push_claims();
        c["event_name"] = json!(event);
        refused_with(&exchange(&app, &token(&c), push_build()).await, 403, "project token");
    }
    assert_eq!(projects().await?, vec![]);
    Ok(())
}
