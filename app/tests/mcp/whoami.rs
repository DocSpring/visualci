//! whoami stays short (sc-11695): the person's GitHub installations once, each organization's project count with at
//! most 20 names, and the project for the repository the agent is working in, or how to add it.

use super::*;

#[laravel::test]
async fn whoami_lists_installations_once_and_finds_the_repositorys_project(app: Application) -> laravel::Result<()> {
    const TEST: &str = "whoami_lists_installations_once_and_finds_the_repositorys_project";
    let f = fixture().await?;
    let t = &f.user_token;
    let (err, me) = call_named(&app, TEST, "no-repository", t, "whoami", json!({})).await;
    assert!(!err, "{me}");
    let org = &me["organizations"][0];
    assert_eq!(org["project_count"], 2, "{me}");
    assert_eq!(org["projects"].as_array().map(Vec::len), Some(2));
    assert!(org.get("more_projects").is_none());
    assert!(org["setup"].get("installations").is_none(), "once, at the top: {me}");
    assert!(me["installations"].is_array(), "{me}");
    assert!(me.get("repository").is_none(), "only when asked: {me}");

    let project_id = f.project_id;
    db::query!("UPDATE projects SET repository_url = 'https://github.com/Acme/Invoices' WHERE id = {project_id}")
        .update()
        .await?;
    let (err, me) = call_named(&app, TEST, "found", t, "whoami", json!({ "repository": "acme/invoices" })).await;
    assert!(!err, "{me}");
    assert_eq!(me["repository"]["project"], format!("{}/pdfs", f.org));
    // A git remote finds it, whatever its case
    let remote = json!({ "repository": "git@github.com:acme/invoices.git" });
    let (err, me) = call_named(&app, TEST, "git-remote", t, "whoami", remote).await;
    assert!(!err, "{me}");
    assert_eq!(me["repository"], json!({ "name": "acme/invoices", "project": format!("{}/pdfs", f.org) }));

    // One that isn't a project yet: how to add it, in the only organization
    let (err, me) =
        call_named(&app, TEST, "not-found", t, "whoami", json!({ "repository": "https://github.com/acme/web" })).await;
    assert!(!err, "{me}");
    let r = &me["repository"];
    assert_eq!(r["project"], Value::Null, "{me}");
    assert_eq!(r["next"], "add_repository");
    assert!(r["how"].as_str().is_some_and(|h| h.contains(&format!("/{}/repositories", f.org))), "{me}");

    // Not a repository's name: the answer says so, rather than leaving it out
    let (err, me) = call_named(&app, TEST, "bad-argument", t, "whoami", json!({ "repository": "web" })).await;
    assert!(!err, "{me}");
    assert_eq!(me["repository"], json!({ "given": "web", "error": "give owner/name, a URL or a git remote" }));
    Ok(())
}

/// More than 20 projects: their count, the first 20 names, and where to find the rest.
#[laravel::test]
async fn whoami_names_at_most_20_projects_an_organization(app: Application) -> laravel::Result<()> {
    const TEST: &str = "whoami_names_at_most_20_projects_an_organization";
    let f = fixture().await?;
    for n in 0..20 {
        create!(app::models::Project {
            pid: laravel::str::uuid7(),
            organization_id: f.organization_id,
            slug: format!("more-{n:02}"),
            name: format!("More {n}")
        })
        .await?;
    }
    let (err, me) = call(&app, TEST, &f.user_token, "whoami", json!({})).await;
    assert!(!err, "{me}");
    let org = &me["organizations"][0];
    assert_eq!(org["project_count"], 22);
    assert_eq!(org["projects"].as_array().map(Vec::len), Some(20));
    assert_eq!(org["more_projects"], "get_organization lists all 22");
    Ok(())
}
