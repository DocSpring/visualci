//! Linking a project to its repository: only a maintainer of it may, VisualCI must reach it (the GitHub App
//! installed, the GitLab bot a Developer), a repository has one project (moving it from another organization tells
//! that one), and an empty URL unlinks.

use crate::github_key::app_key;
use app::forge::link::link_repository;
use app::models::{Project, User};
use app::testing::fixtures;
use laravel::db;
use laravel::http::client;
use laravel::model::create;
use laravel::testing::prelude::*;

/// The GitHub App and the gitlab.com bot both set up.
fn forges() -> Application {
    app::testing::configure()
        .with_env("VISUALCI_GITHUB_APP_ID", "1")
        .with_env("VISUALCI_GITHUB_APP_PRIVATE_KEY_BASE64", app_key())
        .with_env("VISUALCI_GITLAB_BOT_TOKEN", "bot-token")
        .create()
}

/// Ada, with a GitHub identity (1001) and a gitlab.com one (2002), admin of `acme` and its project `web`.
async fn ada_and_web() -> laravel::Result<(User, Project)> {
    let ada = create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let id = ada.id;
    db::query!(
        "INSERT INTO identities (user_id, forge, site, forge_user_id, login, created_at, updated_at) \
         VALUES ({id}, 'github', '', '1001', 'ada', now(), now()), ({id}, 'gitlab', '', '2002', 'ada', now(), now())"
    )
    .insert()
    .await?;
    let org = fixtures::organization("acme").await?;
    fixtures::member(&org, &ada, "admin").await?;
    let web = fixtures::project(&org, "web").await?;
    Ok((ada, web))
}

/// GitHub's answers for acme/web's installation (7) and Ada's `role` on it.
fn ada_maintains(role: &str) -> client::HttpFake {
    client::fake()
        .with("api.github.com/repos/acme/web/installation", json!({ "id": 7 }))
        .with("api.github.com/app/installations/7/access_tokens", json!({ "token": "t" }))
        .with("api.github.com/user/1001", json!({ "id": 1001, "login": "ada" }))
        .with("api.github.com/repos/acme/web/collaborators/ada", client::response().status(204))
        .with("api.github.com/repos/acme/web/collaborators/ada/permission", json!({ "role_name": role }))
}

/// GitHub's answers for acme/web: the App installed (7), and Ada's role on it.
fn github(role: &str) -> client::HttpFake {
    ada_maintains(role)
        .with(
            "api.github.com/repositories/42",
            json!({ "id": 42, "full_name": "acme/web", "private": false, "license": { "spdx_id": "MIT" } }),
        )
        // Linking by a typed URL finds the ID by name; the visibility and licence check asks by ID, so this answer
        // (private, no licence) must never decide it
        .with("api.github.com/repos/acme/web", json!({ "id": 42, "private": true, "license": null }))
}

/// GitHub's answers for acme/web when GitHub says NOASSERTION: Ada an admin of it, its LICENSE file `licence`, and the
/// repository public or `private`.
fn licence_file_github(licence: &str, private: bool) -> client::HttpFake {
    use base64::Engine;
    let noassertion = json!({ "key": "other", "spdx_id": "NOASSERTION" });
    let repo = json!({ "id": 42, "full_name": "acme/web", "private": private, "license": noassertion });
    ada_maintains("admin")
        .with(
            "api.github.com/repositories/42/license",
            json!({ "path": "LICENSE", "encoding": "base64",
                    "content": base64::engine::general_purpose::STANDARD.encode(licence), "license": noassertion }),
        )
        .with("api.github.com/repositories/42", repo.clone())
        .with("api.github.com/repos/acme/web", repo)
}

#[laravel::test(app = forges)]
async fn a_maintainer_links_a_github_repository(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let github = github("maintain");
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert_eq!(linked.forge.as_deref(), Some("github"));
    assert_eq!(linked.repository_url.as_deref(), Some("https://github.com/acme/web"));
    assert_eq!(linked.repository_id.as_deref(), Some("42"));
    assert_eq!(linked.forge_installation.as_deref(), Some("7"));
    assert_eq!(linked.linked_by, Some(ada.id));
    assert!(linked.repository_public, "linking checks the repository at once, by its ID");
    assert!(linked.public, "a public repository's project is public as soon as it's linked (sc-12351)");
    let urls: Vec<String> = github.sent().iter().map(|r| r.url().to_string()).collect();
    assert!(urls.iter().any(|u| u == "https://api.github.com/repositories/42"), "{urls:?}");

    let unlinked = link_repository(linked, &ada, "", None, false).await?;
    assert!(!unlinked.public, "a project with no repository is private");
    assert_eq!((unlinked.forge, unlinked.repository_url, unlinked.forge_installation), (None, None, None));
    Ok(())
}

/// GitHub says NOASSERTION for pdfmake's MIT licence (a two-line copyright): linking reads its LICENSE file instead,
/// and the project is open source.
#[laravel::test(app = forges)]
async fn a_licence_github_cant_name_is_read_from_the_file(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let _github = licence_file_github(include_str!("../src/forge/licences/pdfmake-LICENSE"), false);
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert!(linked.repository_public);
    assert!(linked.open_source, "{:?}", linked.open_source_note);
    assert_eq!(linked.open_source_note.as_deref(), Some("Public, MIT, read from LICENSE."));
    Ok(())
}

/// 3Dmol.js's LICENSE is BSD-3-Clause followed by the notices of code it bundles (GLmol, Three.js, jQuery), and GitHub
/// says NOASSERTION; its package.json says BSD-3-Clause. Linking reads the manifest, and the project is open source.
#[laravel::test(app = forges)]
async fn a_licence_its_package_manifest_names_counts(_app: Application) -> laravel::Result<()> {
    use base64::Engine;
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let (ada, web) = ada_and_web().await?;
    let noassertion = json!({ "key": "other", "spdx_id": "NOASSERTION" });
    let _github = ada_maintains("admin")
        .with(
            "api.github.com/repositories/42/license",
            json!({
                "path": "LICENSE",
                "content": b64(include_str!("../src/forge/licences/3dmol-LICENSE")),
                "license": noassertion
            }),
        )
        .with(
            "api.github.com/repositories/42/contents/package.json",
            json!({ "content": b64(r#"{ "name": "3dmol", "license": "BSD-3-Clause" }"#) }),
        )
        .with(
            "api.github.com/repositories/42/contents",
            json!([
                { "name": "LICENSE", "type": "file", "size": 4096 },
                { "name": "package.json", "type": "file", "size": 3000 },
                { "name": "src", "type": "dir", "size": 0 },
            ]),
        )
        .with(
            "api.github.com/repositories/42",
            json!({ "id": 42, "name": "3Dmol.js", "full_name": "acme/web", "private": false, "license": noassertion }),
        )
        .with("api.github.com/repos/acme/web", json!({ "id": 42, "private": true, "license": null }));
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert!(linked.open_source, "{:?}", linked.open_source_note);
    assert_eq!(linked.open_source_note.as_deref(), Some("Public, BSD-3-Clause, read from LICENSE and package.json."));
    Ok(())
}

/// OpenPDF's LICENSE.md names `MPL-2.0 OR LGPL-2.1+` and GitHub says NOASSERTION: linking finds the licences' texts by
/// name in the repository's tree (a module's resources, not the root) and reads them, and the project is open source.
#[laravel::test(app = forges)]
async fn an_spdx_summary_counts_with_its_licences_texts_in_the_tree(_app: Application) -> laravel::Result<()> {
    use base64::Engine;
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let (ada, web) = ada_and_web().await?;
    let noassertion = json!({ "key": "other", "spdx_id": "NOASSERTION" });
    let meta_inf = "openpdf-core/src/main/resources/META-INF";
    let github = ada_maintains("admin")
        .with(
            "api.github.com/repositories/42/license",
            json!({
                "path": "LICENSE.md",
                "content": b64(include_str!("../src/forge/licences/openpdf-LICENSE.md")),
                "license": noassertion
            }),
        )
        .with(
            "api.github.com/repositories/42/git/trees/master?recursive=1",
            json!({ "truncated": false, "tree": [
                { "path": "LICENSE.md", "type": "blob", "size": 632 },
                { "path": format!("{meta_inf}/APACHE-LICENSE-2.0.txt"), "type": "blob", "size": 11358 },
                { "path": format!("{meta_inf}/LGPL-2.1.md"), "type": "blob", "size": 26203 },
                { "path": format!("{meta_inf}/MPL-2.0.txt"), "type": "blob", "size": 16201 },
                { "path": "openpdf-core/src/main/java/org/openpdf/text/pdf/MPL20Thing.java", "type": "blob", "size": 900_000 },
            ] }),
        )
        .with(
            &format!("api.github.com/repositories/42/contents/{meta_inf}/LGPL-2.1.md"),
            json!({ "content": b64(include_str!("../src/forge/licences/openpdf-LGPL-2.1.md")) }),
        )
        .with(
            &format!("api.github.com/repositories/42/contents/{meta_inf}/MPL-2.0.txt"),
            json!({ "content": b64(include_str!("../src/forge/licences/openpdf-MPL-2.0.txt")) }),
        )
        .with(
            "api.github.com/repositories/42",
            json!({
                "id": 42, "full_name": "acme/web", "private": false, "default_branch": "master", "license": noassertion
            }),
        )
        .with("api.github.com/repos/acme/web", json!({ "id": 42, "private": true, "license": null }));
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert!(linked.open_source, "{:?}", linked.open_source_note);
    assert_eq!(
        linked.open_source_note.as_deref(),
        Some(
            "Public, LGPL-2.1-or-later, read from the SPDX expression MPL-2.0 OR LGPL-2.1+ in LICENSE.md, with texts \
             in openpdf-core/src/main/resources/META-INF/LGPL-2.1.md."
        )
    );
    // Only files named after the expression's licences are read, and none too large.
    let urls: Vec<String> = github.sent().iter().map(|r| r.url().to_string()).collect();
    assert!(!urls.iter().any(|u| u.contains("APACHE") || u.contains("MPL20Thing")), "{urls:?}");
    Ok(())
}

#[laravel::test(app = forges)]
async fn a_writer_cannot_link_it(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let _github = github("write");
    let e = link_repository(web, &ada, "https://github.com/acme/web", None, false).await.unwrap_err();
    assert!(
        e.to_string().contains("only an admin or maintainer of acme/web on GitHub can link it (you're write)"),
        "{e}"
    );
    Ok(())
}

#[laravel::test(app = forges)]
async fn the_app_must_be_installed_first(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let _github = client::fake()
        .with("api.github.com/repos/acme/web/installation", client::response().status(404).json(json!({})));
    let e = link_repository(web, &ada, "https://github.com/acme/web", None, false).await.unwrap_err();
    assert!(e.to_string().contains("install the VisualCI GitHub App on it"), "{e}");
    Ok(())
}

#[laravel::test]
async fn a_forge_this_server_has_no_app_for_is_refused(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let e = link_repository(web.clone(), &ada, "https://github.com/acme/web", None, false).await.unwrap_err();
    assert!(e.to_string().contains("GitHub isn't set up on this server"), "{e}");
    let e = link_repository(web, &ada, "https://example.com/acme/web", None, false).await.unwrap_err();
    assert!(e.to_string().contains("isn't a repository URL VisualCI knows"), "{e}");
    Ok(())
}

#[laravel::test(app = forges)]
async fn a_repository_belongs_to_one_organization(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let other = fixtures::organization("other").await?;
    let bob = create!(User { pid: laravel::str::uuid7(), name: "Bob", email: "bob@example.com", staff: false }).await?;
    fixtures::member(&other, &bob, "admin").await?;
    let theirs = fixtures::project(&other, "site").await?;
    let theirs_id = theirs.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '42', \
           forge_installation = '7' WHERE id = {theirs_id}"
    )
    .update()
    .await?;
    let _github = github("admin");

    let e = link_repository(web.clone(), &ada, "https://github.com/acme/web", None, false).await.unwrap_err();
    assert!(e.to_string().contains("acme/web is linked to other (other) on VisualCI"), "{e}");

    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, true).await?;
    assert_eq!(linked.forge_installation.as_deref(), Some("7"));
    let theirs = Project::find(theirs_id).await?.unwrap();
    assert_eq!(theirs.repository_url, None);
    assert!(
        theirs.notice.as_deref().is_some_and(|n| n.starts_with("Ada moved acme/web to acme")),
        "{:?}",
        theirs.notice
    );
    let told: Option<i64> = db::query!("SELECT count(*) FROM emails WHERE kind = 'repository_moved'").scalar().await?;
    assert_eq!(
        told,
        Some(1),
        "the other organization's admins hear about it (it has none here, so the outbox has one)"
    );
    Ok(())
}

/// A repository has one project, in its organization too: a second project linking it is refused, naming the first
/// (its suites are named builds there, since two projects would post the same check names on each commit). The index
/// behind it refuses two live projects on one repository even when two requests pass the check at once; a deleted
/// project's link doesn't count.
#[laravel::test(app = forges)]
async fn a_repository_has_one_project(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let org = app::models::Organization::find_or_fail(web.organization_id).await?;
    let docs = fixtures::project(&org, "docs").await?;
    let _github = github("admin");
    let web = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;

    let e = link_repository(docs.clone(), &ada, "https://github.com/acme/web", None, false).await.unwrap_err();
    let refused = "This repository is already linked to the project acme/web. Unlink it there first, or send these \
                   snapshots to that project as a named build.";
    assert!(e.to_string().contains(refused), "{e}");
    let e = link_repository(docs.clone(), &ada, "https://github.com/acme/web", None, true).await.unwrap_err();
    assert!(e.to_string().contains("already linked to the project acme/web"), "moving is for other organizations: {e}");
    let relinked = link_repository(web.clone(), &ada, "https://github.com/acme/web", None, false).await?;
    assert_eq!(relinked.repository_id.as_deref(), Some("42"), "linking the same project again is fine");

    let docs_id = docs.id;
    let raced = db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '42' \
         WHERE id = {docs_id}"
    )
    .update()
    .await;
    assert!(raced.is_err_and(|e| app::domain::projects::is_unique_violation(&e)), "the index refuses a second link");
    let web_id = web.id;
    db::query!("UPDATE projects SET deleted_at = now() WHERE id = {web_id}").update().await?;
    let docs = link_repository(docs, &ada, "https://github.com/acme/web", None, false).await?;
    assert_eq!(docs.repository_id.as_deref(), Some("42"), "a deleted project's link doesn't hold the repository");
    Ok(())
}

/// A repository deleted and made again under the same name has a new ID: it isn't the old one, so the old one's links
/// in another organization stay where they are, untold.
#[laravel::test(app = forges)]
async fn a_new_repository_under_an_old_name_is_another_repository(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let other = fixtures::organization("other").await?;
    let theirs = fixtures::project(&other, "site").await?;
    let theirs_id = theirs.id;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '41', \
           forge_installation = '7' WHERE id = {theirs_id}"
    )
    .update()
    .await?;
    let _github = github("admin");
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert_eq!(linked.repository_id.as_deref(), Some("42"));
    let theirs = Project::find(theirs_id).await?.unwrap();
    assert_eq!(theirs.repository_url.as_deref(), Some("https://github.com/acme/web"), "the old link stays");
    let told: Option<i64> = db::query!("SELECT count(*) FROM emails WHERE kind = 'repository_moved'").scalar().await?;
    assert_eq!(told, Some(0));
    Ok(())
}

#[laravel::test(app = forges)]
async fn a_maintainer_links_a_gitlab_project_through_the_bot(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let _gitlab = client::fake()
        .with(
            "gitlab.com/api/v4/projects/acme%2Fweb",
            json!({ "id": 9, "visibility": "public", "permissions": { "project_access": { "access_level": 30 } } }),
        )
        .with("gitlab.com/api/v4/projects/acme%2Fweb/members/all/2002", json!({ "access_level": 40 }));
    let linked = link_repository(web, &ada, "https://gitlab.com/acme/web", None, false).await?;
    assert_eq!(linked.forge.as_deref(), Some("gitlab"));
    assert_eq!(linked.forge_installation.as_deref(), Some("bot"));
    assert_eq!(linked.repository_id.as_deref(), Some("9"));
    assert!(linked.public && linked.repository_public, "a public GitLab project's project is public once linked");
    Ok(())
}

#[laravel::test(app = forges)]
async fn the_bot_must_be_a_developer(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let _gitlab = client::fake().with(
        "gitlab.com/api/v4/projects/acme%2Fweb",
        json!({ "id": 9, "permissions": { "project_access": { "access_level": 20 } } }),
    );
    let e = link_repository(web, &ada, "https://gitlab.com/acme/web", None, false).await.unwrap_err();
    assert!(e.to_string().contains("invite @visualci to acme/web as a Developer"), "{e}");
    Ok(())
}

/// Linking the repository a project already links asks for its licence and visibility to be checked again, in a
/// queued job; another URL is linked as usual.
#[laravel::test(app = forges)]
async fn linking_the_same_repository_again_checks_it_again(_app: Application) -> laravel::Result<()> {
    use app::forge::open_source_refresh::{RefreshOpenSource, same_link};
    let (_, web) = ada_and_web().await?;
    let id = web.id;
    db::query!("UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web' WHERE id = {id}")
        .update()
        .await?;
    let web = Project::find_or_fail(id).await?;
    let jobs = laravel::queue::fake();
    assert!(!same_link(&web, "https://github.com/acme/other").await?);
    assert!(jobs.pushed::<RefreshOpenSource>().is_empty());
    assert!(same_link(&web, " https://github.com/acme/web ").await?);
    assert!(jobs.pushed::<RefreshOpenSource>().iter().any(|j| j.job().project_id == id));
    // A GitLab project isn't linked again either, but its licence isn't read yet: no job.
    db::query!("UPDATE projects SET forge = 'gitlab', repository_url = 'https://gitlab.com/acme/web' WHERE id = {id}")
        .update()
        .await?;
    assert!(same_link(&Project::find_or_fail(id).await?, "https://gitlab.com/acme/web").await?);
    assert_eq!(jobs.pushed::<RefreshOpenSource>().len(), 1);
    Ok(())
}

/// zint's LICENSE is prose: BSD for the library and GPL for the frontends, changed "under the following conditions"
/// (keep the names; British English in the manual). It isn't a licence word for word, and the check never reads free
/// sentences as a licence. Staff read it and grant it: it counts while the repository is public, checks keep it, and a
/// private repository still ends it.
#[laravel::test(app = forges)]
async fn a_staff_grant_counts_a_licence_written_as_prose(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let zint = include_str!("../src/forge/licences/zint-LICENSE");
    let public = licence_file_github(zint, false);
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert!(
        linked.repository_public && !linked.open_source,
        "prose isn't read as a licence: {:?}",
        linked.open_source_note
    );

    let reason = "library BSD-3-Clause (in every backend source), frontends GPL-3.0-or-later";
    app::forge::open_source_grant::set(linked.id, Some(reason), None).await?;
    let granted = Project::find_or_fail(linked.id).await?;
    assert!(granted.open_source, "{:?}", granted.open_source_note);
    assert_eq!(
        granted.open_source_note.as_deref(),
        Some(format!("Public, counted as open source by VisualCI staff: {reason}").as_str())
    );

    // The daily check reads the file again, and keeps the grant
    let github_app = laravel::config().get::<app::config::GithubApp>().cloned().expect("the GitHub App");
    app::forge::open_source::refresh(&github_app, linked.id).await?;
    assert!(Project::find_or_fail(linked.id).await?.open_source, "a check keeps the grant");
    drop(public);

    // A private repository never counts
    let _private = licence_file_github(zint, true);
    app::forge::open_source::refresh(&github_app, linked.id).await?;
    let private = Project::find_or_fail(linked.id).await?;
    assert!(!private.open_source && !private.repository_public, "{:?}", private.open_source_note);
    assert!(!private.public, "a private repository's project is private");

    // GitHub says it's public again: the project follows at once (the webhook queues a check)
    let _public_again = licence_file_github(zint, false);
    app::forge::events::RepositoryVisibilityChanged { project_id: linked.id, private: false }.dispatch().await?;
    assert!(Project::find_or_fail(linked.id).await?.public, "a repository made public makes its project public");
    Ok(())
}

/// A GNU notice that points to its licence's text outside the root (Redmine's LICENSE.txt: "see the `COPYING` file
/// located in the `doc` directory") counts when that file is the licence word for word.
#[laravel::test(app = forges)]
async fn a_gnu_notice_pointing_to_its_text_in_a_folder_is_open_source(_app: Application) -> laravel::Result<()> {
    use base64::Engine;
    let (ada, web) = ada_and_web().await?;
    let copying = include_str!("../src/forge/licences/redmine-COPYING");
    let _github = licence_file_github(include_str!("../src/forge/licences/redmine-LICENSE.txt"), false)
        .with(
            "api.github.com/repositories/42/contents/doc/COPYING",
            json!({ "encoding": "base64", "size": copying.len(),
                    "content": base64::engine::general_purpose::STANDARD.encode(copying) }),
        )
        // Its root has no other licence file
        .with("api.github.com/repositories/42/contents", json!([{ "name": "LICENSE", "type": "file", "size": 1200 }]));
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert!(linked.open_source, "{:?}", linked.open_source_note);
    let note = linked.open_source_note.unwrap_or_default();
    assert!(note.contains("GPL-2.0-or-later") && note.contains("doc/COPYING"), "{note}");
    Ok(())
}

/// The same notice with nothing at the path it names: a notice alone doesn't make a project open source.
#[laravel::test(app = forges)]
async fn a_gnu_notice_whose_text_is_missing_is_not_open_source(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let _github = licence_file_github(include_str!("../src/forge/licences/redmine-LICENSE.txt"), false)
        .with(
            "api.github.com/repositories/42/contents/doc/COPYING",
            client::response().status(404).json(json!({ "message": "Not Found" })),
        )
        .with("api.github.com/repositories/42/contents", json!([{ "name": "LICENSE", "type": "file", "size": 1200 }]));
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    // Checked (the repository's public), and not open source
    assert!(linked.repository_public && !linked.open_source, "{:?}", linked.open_source_note);
    Ok(())
}

/// Prawn's LICENSE offers "either the terms of the GPLv2 or GPLv3 (see GPLv2 and GPLv3 files), or the conditions
/// below" (Ruby's terms), and GitHub says NOASSERTION. The GPL's texts are beside it in the root: open source.
#[laravel::test(app = forges)]
async fn a_choice_of_the_gpl_in_rubys_shape_is_open_source(_app: Application) -> laravel::Result<()> {
    use base64::Engine;
    let (ada, web) = ada_and_web().await?;
    let file = |text: &str| {
        json!({ "encoding": "base64", "size": text.len(),
                "content": base64::engine::general_purpose::STANDARD.encode(text) })
    };
    let gpl2 = include_str!("../src/forge/licences/prawn-GPLv2");
    let root: Vec<_> = ["LICENSE", "COPYING", "GPLv2", "GPLv3", "prawn.gemspec"]
        .iter()
        .map(|n| json!({ "name": n, "type": "file", "size": 40_000 }))
        .collect();
    let noassertion = json!({ "key": "other", "spdx_id": "NOASSERTION" });
    let mut licence = file(include_str!("../src/forge/licences/prawn-LICENSE"));
    licence["path"] = json!("LICENSE");
    licence["license"] = noassertion.clone();
    let _github = ada_maintains("admin")
        .with("api.github.com/repositories/42/license", licence)
        .with("api.github.com/repositories/42/contents/GPLv2", file(gpl2))
        .with("api.github.com/repositories/42/contents/GPLv3", file(include_str!("../src/forge/licences/prawn-GPLv3")))
        .with(
            "api.github.com/repositories/42/contents/COPYING",
            file(include_str!("../src/forge/licences/prawn-COPYING")),
        )
        .with(
            "api.github.com/repositories/42/contents/prawn.gemspec",
            file(include_str!("../src/forge/licences/prawn.gemspec")),
        )
        .with("api.github.com/repositories/42/contents", json!(root))
        // The offer names the project: "You can redistribute Prawn"
        .with(
            "api.github.com/repositories/42",
            json!({ "id": 42, "name": "prawn", "full_name": "acme/web", "private": false, "license": noassertion }),
        )
        .with("api.github.com/repos/acme/web", json!({ "id": 42, "private": true, "license": null }));
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert!(linked.open_source, "{:?}", linked.open_source_note);
    let note = linked.open_source_note.unwrap_or_default();
    assert!(note.contains("GPL-2.0-only") && note.contains("GPLv2"), "{note}");
    Ok(())
}

/// GitHub's answers for acme/web with Ada an admin and the repository's default branch `branch`.
fn github_default_branch(branch: &str) -> client::HttpFake {
    let repo = json!({ "id": 42, "full_name": "acme/web", "private": false, "default_branch": branch,
                       "license": { "spdx_id": "MIT" } });
    ada_maintains("admin")
        .with("api.github.com/repositories/42", repo.clone())
        .with("api.github.com/repos/acme/web", repo)
}

/// A project's default branch follows its repository's (antvis/l7's is `v3`, and its project stayed on `main`): on
/// linking, and when the repository's default changes, unless the project was moved to another branch on purpose.
#[laravel::test(app = forges)]
async fn the_default_branch_follows_its_repository(_app: Application) -> laravel::Result<()> {
    let (ada, web) = ada_and_web().await?;
    let v3 = github_default_branch("v3");
    let linked = link_repository(web, &ada, "https://github.com/acme/web", None, false).await?;
    assert_eq!(linked.default_branch, "v3");
    drop(v3);

    // The repository's default changes: the project, still on the old one, follows at the next check.
    let github_app = laravel::config().get::<app::config::GithubApp>().cloned().expect("the GitHub App");
    let trunk = github_default_branch("trunk");
    app::forge::open_source::refresh(&github_app, linked.id).await?;
    assert_eq!(Project::find_or_fail(linked.id).await?.default_branch, "trunk");
    drop(trunk);

    // Someone picks another branch: a later change of the repository's default leaves it there.
    let id = linked.id;
    db::query!("UPDATE projects SET default_branch = 'release' WHERE id = {id}").update().await?;
    let _next = github_default_branch("next");
    app::forge::open_source::refresh(&github_app, id).await?;
    assert_eq!(Project::find_or_fail(id).await?.default_branch, "release");
    Ok(())
}

/// Projects linked before the default branch was read (`repository_default_branch` empty) move from `main`, where every
/// project started, at their first check; one an owner moved elsewhere stays.
#[laravel::test(app = forges)]
async fn the_first_check_moves_only_projects_still_on_main(_app: Application) -> laravel::Result<()> {
    let (_, web) = ada_and_web().await?;
    let org = app::models::Organization::find_or_fail(web.organization_id).await?;
    let docs = fixtures::project(&org, "docs").await?;
    let (web_id, docs_id) = (web.id, docs.id);
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '42', \
           forge_installation = '7' WHERE id = {web_id}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/docs', repository_id = '43', \
           forge_installation = '7', default_branch = 'gh-pages' WHERE id = {docs_id}"
    )
    .update()
    .await?;
    let _github = github_default_branch("master").with(
        "api.github.com/repositories/43",
        json!({ "id": 43, "full_name": "acme/docs", "private": false, "default_branch": "master",
                "license": { "spdx_id": "MIT" } }),
    );
    let github_app = laravel::config().get::<app::config::GithubApp>().cloned().expect("the GitHub App");
    app::forge::open_source::refresh(&github_app, web_id).await?;
    app::forge::open_source::refresh(&github_app, docs_id).await?;
    assert_eq!(Project::find_or_fail(web_id).await?.default_branch, "master");
    assert_eq!(Project::find_or_fail(docs_id).await?.default_branch, "gh-pages");
    Ok(())
}

/// The daily checks take projects whose default branch was never followed before routine rechecks, so a backlog (every
/// linked project made due at once, as #772's migration did) reaches the branches first, and `/status` says how long
/// the oldest has waited.
#[laravel::test(app = forges)]
async fn the_daily_checks_follow_default_branches_first(app: Application) -> laravel::Result<()> {
    let (_, web) = ada_and_web().await?;
    let org = app::models::Organization::find_or_fail(web.organization_id).await?;
    let docs = fixtures::project(&org, "docs").await?;
    let (web_id, docs_id) = (web.id, docs.id);
    // web was linked three days ago and never checked; docs is followed, its daily recheck two days overdue
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/web', repository_id = '42', \
           forge_installation = '7', created_at = now() - interval '3 days' WHERE id = {web_id}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE projects SET forge = 'github', repository_url = 'https://github.com/acme/docs', repository_id = '43', \
           forge_installation = '7', repository_default_branch = 'main', \
           repository_checked_at = now() - interval '2 days' WHERE id = {docs_id}"
    )
    .update()
    .await?;
    let due = app::forge::open_source::due_now().await?;
    assert_eq!(due.iter().filter(|id| [web_id, docs_id].contains(id)).collect::<Vec<_>>(), [&web_id, &docs_id]);
    let status = app.get("/status").await;
    status.assert_ok();
    let waited = status.json()["oldest_repository_check_seconds"].as_i64().unwrap_or_default();
    assert!(waited >= 3 * 86_400, "web, never checked, counts from its creation: {waited}");

    let _github = github_default_branch("master").with(
        "api.github.com/repositories/43",
        json!({ "id": 43, "full_name": "acme/docs", "private": false, "default_branch": "main",
                "license": { "spdx_id": "MIT" } }),
    );
    let github_app = laravel::config().get::<app::config::GithubApp>().cloned().expect("the GitHub App");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    app::forge::sync::recheck_due(&github_app, until).await?;
    assert_eq!(Project::find_or_fail(web_id).await?.default_branch, "master");
    assert_eq!(Project::find_or_fail(docs_id).await?.default_branch, "main");
    assert!(app::forge::open_source::due_now().await?.iter().all(|id| ![web_id, docs_id].contains(id)), "both checked");
    Ok(())
}

/// A repository whose daily check errors is recorded and tried again later (hourly for a day, then daily), after every
/// other due project, rather than heading every run; a check that answers clears it.
#[laravel::test(app = forges)]
async fn a_repository_whose_check_errors_is_tried_again_after_the_rest(_app: Application) -> laravel::Result<()> {
    let (_, web) = ada_and_web().await?;
    let org = app::models::Organization::find_or_fail(web.organization_id).await?;
    let api = fixtures::project(&org, "api").await?;
    let (web_id, api_id) = (web.id, api.id);
    for (id, repo, number) in [(web_id, "web", "42"), (api_id, "api", "44")] {
        let url = format!("https://github.com/acme/{repo}");
        db::query!(
            "UPDATE projects SET forge = 'github', repository_url = {url}, repository_id = {number}, \
               forge_installation = '7' WHERE id = {id}"
        )
        .update()
        .await?;
    }
    let github = github_default_branch("master").with("api.github.com/repositories/44", 500u16);
    let github_app = laravel::config().get::<app::config::GithubApp>().cloned().expect("the GitHub App");
    let soon = || std::time::Instant::now() + std::time::Duration::from_secs(60);
    app::forge::sync::recheck_due(&github_app, soon()).await?;
    assert_eq!(failing(api_id).await?, (true, true), "the error is recorded");
    assert_eq!(failing(web_id).await?, (false, false));
    assert_eq!(due(&[web_id, api_id]).await?, Vec::<i64>::new(), "tried again in an hour, not at once");

    // An hour later it's due again, after a project whose default branch was never followed
    db::query!("UPDATE projects SET repository_check_attempted_at = now() - interval '2 hours' WHERE id = {api_id}")
        .update()
        .await?;
    db::query!(
        "UPDATE projects SET repository_checked_at = NULL, repository_default_branch = NULL WHERE id = {web_id}"
    )
    .update()
    .await?;
    assert_eq!(due(&[web_id, api_id]).await?, [web_id, api_id]);
    // Failing for over a day: tried again daily (api still has no successful check, so only the backoff holds it)
    db::query!("UPDATE projects SET repository_check_failed_since = now() - interval '3 days' WHERE id = {api_id}")
        .update()
        .await?;
    db::query!("UPDATE projects SET repository_checked_at = now() WHERE id = {web_id}").update().await?;
    assert_eq!(due(&[web_id, api_id]).await?, Vec::<i64>::new(), "two hours since its last try: not yet");

    // A check that answers clears it
    drop(github);
    let _github = github_default_branch("master").with(
        "api.github.com/repositories/44",
        json!({ "id": 44, "full_name": "acme/api", "private": false, "default_branch": "main",
                "license": { "spdx_id": "MIT" } }),
    );
    db::query!("UPDATE projects SET repository_check_attempted_at = now() - interval '2 days' WHERE id = {api_id}")
        .update()
        .await?;
    app::forge::open_source::refresh(&github_app, api_id).await?;
    assert_eq!(failing(api_id).await?, (false, false));
    Ok(())
}

/// Whether a project has no successful repository check yet, and whether its check is failing.
async fn failing(id: i64) -> laravel::Result<(bool, bool)> {
    let row = db::query!(
        "SELECT repository_checked_at IS NULL AS unchecked, repository_check_failed_since IS NOT NULL AS failing \
         FROM projects WHERE id = {id}"
    )
    .select_one()
    .await?
    .expect("the project");
    Ok((row.try_get("unchecked")?, row.try_get("failing")?))
}

/// The daily checks due now among these projects, in the order they run.
async fn due(among: &[i64]) -> laravel::Result<Vec<i64>> {
    Ok(app::forge::open_source::due_now().await?.into_iter().filter(|id| among.contains(id)).collect())
}
