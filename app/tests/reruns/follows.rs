//! A follower's build page (`reruns::follow`): it shows the followed build's result under its own number.

use super::*;
use app::domain::reruns::followed_in;
use laravel::model::create;

/// Build #2 (`two`), a twin of #1 (`one`) on pull request 7: its page names #1 and why, as a notice rather than a
/// settings warning, and shows #1's counts and snapshots under #2's number, never #2's uncompared ones.
pub(super) async fn page(app: &Application, one: &Build, two: &Build) -> laravel::Result<()> {
    let project = app::models::Project::find_or_fail(two.project_id).await?;
    let org = app::models::Organization::find_or_fail(project.organization_id).await?;
    let email = format!("{}@example.com", laravel::str::uuid7());
    let member =
        create!(app::models::User { pid: laravel::str::uuid7(), name: "Ana", email: email, staff: false }).await?;
    fixtures::member(&org, &member, "member").await?;
    let page =
        app.get(format!("/api/ui/orgs/{}/projects/{}/builds/2", org.slug, project.slug)).acting_as(&member).await;
    page.assert_ok();
    let body = page.json();
    let shown = body["build"].clone();
    assert_eq!(shown["follows"], json!({ "build": 1, "kind": "twin" }), "{shown}");
    assert!(!shown["warnings"].as_array().unwrap().contains(&json!(twin_warning(1))), "{shown}");
    // Under its own number and pull request, #1's result: its counts and snapshots, never #2's uncompared ones.
    assert_eq!((&shown["number"], &shown["pr_number"]), (&json!(2), &json!(7)), "{shown}");
    assert_eq!(shown["stats"], json!(app::domain::builds::stats(one)), "{shown}");
    assert_eq!(two.stats, one.stats, "the lists of builds count #1's snapshots for it too");
    let ids: Vec<&str> = body["snapshots"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
    let ones: Vec<String> = app::models::Snapshot::query()
        .filter(app::models::Snapshot::build_id.eq(one.id))
        .get()
        .await?
        .into_iter()
        .map(|s| s.pid.to_string())
        .collect();
    assert_eq!(ids, ones, "{body}");
    assert_eq!(body["snapshots"][0]["state"], "added", "{body}");
    Ok(())
}

/// A follower moved on to a superseding build drops the warning naming the build it followed: its page names one.
#[test]
fn the_build_a_warning_says_this_build_follows_is_read_from_it() {
    assert_eq!(followed_in(&twin_warning(5)), Some(5));
    assert_eq!(followed_in(&covered_warning(12)), Some(12));
    assert_eq!(followed_in(&behind_warning(7)), Some(7));
    assert_eq!(followed_in("Build #5 used an old visualci.yml."), None);
    assert_eq!(followed_in(&format!("{} (again)", twin_warning(5))), None);
}
