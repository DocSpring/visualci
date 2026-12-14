//! Agents' near misses (sc-11821): an argument sent under the name another tool's output uses runs as the tool's own,
//! with a note naming the real one, and a project the caller can't see is answered with the projects it can.

use super::*;

#[laravel::test]
async fn names_agents_reach_for_run_with_a_note_and_a_missing_project_lists_the_closest(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "names_agents_reach_for_run_with_a_note_and_a_missing_project_lists_the_closest";
    let f = fixture().await?;
    let (u, p) = (&f.user_token, &f.project_token);
    let (err, build) = call(&app, TEST, p, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    let id = build["id"].as_str().unwrap().to_string();
    let (err, done) = call(&app, TEST, p, "finalize_build", json!({ "build": id, "allow_empty": true })).await;
    assert!(!err, "{done}");

    // `number`, as list_builds names it: the build comes back, with the note first in the content.
    let project = format!("{}/pdfs", f.org);
    let (_, raw) = raw_call(&app, u, "get_build", json!({ "project": project, "number": 1 })).await;
    assert_eq!(raw["isError"], json!(false), "{raw}");
    assert_eq!(raw["content"][0]["text"], "Read `number` as `build`: get_build takes `build`.", "{raw}");
    assert_eq!(raw["structuredContent"]["number"], 1, "{raw}");

    // `snapshot` for get_snapshot's `name`: read, so the answer is about the snapshot, not the argument.
    let (_, raw) = raw_call(&app, u, "get_snapshot", json!({ "project": project, "build": 1, "snapshot": "x" })).await;
    let text = raw.to_string();
    assert!(text.contains("Read `snapshot` as `name`") && !text.contains("doesn't take"), "{raw}");

    // Both names: `number` is refused, as any unknown argument is.
    let (err, both) = call(&app, TEST, u, "get_build", json!({ "project": project, "number": 1, "build": 1 })).await;
    assert!(err && both.as_str().unwrap().starts_with("get_build doesn't take `number`."), "{both}");

    // `state` for get_build's `states`.
    let (_, raw) = raw_call(&app, u, "get_build", json!({ "project": project, "build": 1, "state": "changed" })).await;
    assert_eq!(raw["content"][0]["text"], "Read `state` as `states`: get_build takes `states`.", "{raw}");

    // Under another organization: the one project of that name, with a note saying which.
    let (_, raw) = raw_call(&app, u, "get_project", json!({ "project": "elsewhere/pdfs" })).await;
    assert_eq!(raw["isError"], json!(false), "{raw}");
    let note = format!("Read `elsewhere/pdfs` as `{}/pdfs`, the one project named pdfs you can see.", f.org);
    assert_eq!(raw["content"][0]["text"], note, "{raw}");
    assert_eq!(raw["structuredContent"]["project"], format!("{}/pdfs", f.org), "{raw}");
    // Nothing alike: the projects it can see.
    let (_, missing) = call(&app, TEST, u, "get_project", json!({ "project": "elsewhere/docs" })).await;
    assert_eq!(
        missing.as_str().unwrap(),
        format!("no project elsewhere/docs that you can see. Projects you can see: {0}/pdfs, {0}/shots", f.org)
    );
    Ok(())
}

/// sc-12744: a project named as its forge names the repository is found through the repository it's linked to, and
/// a build's name is answered with the project that has those builds.
#[laravel::test]
async fn a_project_is_found_by_its_repository_and_a_build_name_names_its_project(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "a_project_is_found_by_its_repository_and_a_build_name_names_its_project";
    let f = fixture().await?;
    let (u, p) = (&f.user_token, &f.project_token);
    let id = f.project_id;
    let url = "https://github.com/Acme-Corp/pdf-lib";
    db::query!("UPDATE projects SET forge = 'github', repository_url = {url} WHERE id = {id}").update().await?;
    let (err, found) = call(&app, TEST, u, "get_project", json!({ "project": "acme-corp/pdf-lib" })).await;
    assert!(!err, "{found}");
    assert_eq!(found["project"], format!("{}/pdfs", f.org), "{found}");

    let build = json!({ "commit": "abc", "branch": "main", "name": "journeys" });
    let (err, build) = call(&app, TEST, p, "create_build", build).await;
    assert!(!err, "{build}");
    let (err, missing) = call(&app, TEST, u, "list_builds", json!({ "project": "visualci/journeys" })).await;
    assert!(err, "{missing}");
    assert_eq!(
        missing.as_str().unwrap(),
        format!(
            "no project visualci/journeys that you can see. journeys is a build name in {}/pdfs: use that project",
            f.org
        )
    );

    // Two projects linked to the same repository: both named, neither chosen.
    let org_id = f.organization_id;
    db::query!("UPDATE projects SET repository_url = {url} WHERE organization_id = {org_id}").update().await?;
    let (err, both) = call(&app, TEST, u, "get_project", json!({ "project": "Acme-Corp/pdf-lib" })).await;
    assert!(err, "{both}");
    assert_eq!(
        both.as_str().unwrap(),
        format!(
            "no project Acme-Corp/pdf-lib that you can see. The repository Acme-Corp/pdf-lib is linked to {0}/pdfs, \
             {0}/shots: name one of them",
            f.org
        )
    );
    Ok(())
}

/// A project named under the wrong organization is found only when it's the caller's one project of that name. Two
/// of that name, or a real project of exactly the name asked for that the caller can't see: refused, nothing chosen.
#[laravel::test]
async fn a_wrong_organization_finds_the_one_project_of_that_name_and_never_picks_between_two(
    app: Application,
) -> laravel::Result<()> {
    const TEST: &str = "a_wrong_organization_finds_the_one_project_of_that_name_and_never_picks_between_two";
    let f = fixture().await?;
    let u = &f.user_token;
    let org_id = f.organization_id;
    let user_id: Option<i64> =
        db::query!("SELECT user_id FROM memberships WHERE organization_id = {org_id}").scalar().await?;
    let user_id = user_id.expect("the fixture's owner");
    let user = User::find_or_fail(user_id).await?;

    // Someone else's organization with a project named pdfs: it exists, but this caller can't see it.
    let theirs = "wrong-org-theirs".to_string();
    let other = create!(Organization { pid: laravel::str::uuid7(), slug: theirs.clone(), name: "Theirs" }).await?;
    create!(app::models::Project { pid: laravel::str::uuid7(), organization_id: other.id, slug: "pdfs", name: "PDFs" })
        .await?;
    let (err, refused) = call(&app, TEST, u, "get_project", json!({ "project": format!("{theirs}/pdfs") })).await;
    assert!(err, "{refused}");
    let did_you_mean = format!("no project {theirs}/pdfs that you can see. Did you mean {}/pdfs?", f.org);
    assert_eq!(refused.as_str().unwrap(), did_you_mean);

    // A second organization of the caller's own with a pdfs project: two of that name, so neither is chosen.
    let second = "wrong-org-second".to_string();
    let own = create!(Organization { pid: laravel::str::uuid7(), slug: second.clone(), name: "Second" }).await?;
    app::testing::fixtures::member(&own, &user, "admin").await?;
    create!(app::models::Project { pid: laravel::str::uuid7(), organization_id: own.id, slug: "pdfs", name: "PDFs" })
        .await?;
    let approve = json!({ "project": "elsewhere/pdfs", "build": 1, "action": "approve" });
    let (err, refused) = call(&app, TEST, u, "review", approve).await;
    assert!(err, "{refused}");
    // The fixture's organization (`org-…`) sorts first.
    let both = format!("no project elsewhere/pdfs that you can see. Did you mean {}/pdfs or {second}/pdfs?", f.org);
    assert_eq!(refused.as_str().unwrap(), both);
    Ok(())
}

/// What agents reached for on 8 and 12 Dec: a build CI hadn't made yet, `contact_sheet` with `names` (sent as a list's
/// JSON text) and `tile_width`, which has no counterpart.
#[laravel::test]
async fn a_missing_build_names_the_newest_and_contact_sheet_takes_names(app: Application) -> laravel::Result<()> {
    const TEST: &str = "a_missing_build_names_the_newest_and_contact_sheet_takes_names";
    let f = fixture().await?;
    let (u, p) = (&f.user_token, &f.project_token);
    let (err, build) = call(&app, TEST, p, "create_build", json!({ "commit": "abc", "branch": "main" })).await;
    assert!(!err, "{build}");
    let id = build["id"].as_str().unwrap().to_string();
    let (err, done) = call(&app, TEST, p, "finalize_build", json!({ "build": id, "allow_empty": true })).await;
    assert!(!err, "{done}");
    let project = format!("{}/pdfs", f.org);

    let (err, missing) = call(&app, TEST, u, "get_build", json!({ "project": project, "build": 99 })).await;
    assert!(err, "{missing}");
    assert_eq!(missing.as_str().unwrap(), "no build 99 in this project: its newest is #1");

    let sheet = json!({ "project": project, "build": 1, "names": "[\"home\"]", "tile_width": "700" });
    let (err, refused) = call(&app, TEST, u, "contact_sheet", sheet).await;
    assert!(err, "{refused}");
    let hint = "contact_sheet doesn't take `tile_width`. `tile_width`: tiles are as wide as `columns` allows, so fewer \
                columns make wider tiles.";
    assert!(refused.as_str().unwrap().starts_with(hint), "{refused}");

    let (err, sheet) =
        call(&app, TEST, u, "contact_sheet", json!({ "project": project, "build": 1, "names": "[\"home\"]" })).await;
    assert!(!err, "{sheet}");
    let sheet: Value = serde_json::from_str(sheet.as_str().unwrap()).unwrap();
    assert_eq!(sheet["not_found"], json!(["home"]), "{sheet}");
    assert_eq!(sheet["total"], 0, "{sheet}");
    Ok(())
}

/// The whole `result` of a call, for the content blocks `call` folds into one value.
async fn raw_call(app: &Application, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let response = app
        .post("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .json(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }),
        )
        .header("accept", "application/json, text/event-stream")
        .await;
    response.assert_ok();
    let result = response.json()["result"].clone();
    (result["isError"].as_bool().unwrap_or(false), result)
}
