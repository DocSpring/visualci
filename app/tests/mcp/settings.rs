//! Project settings through MCP: a build's visualci.yml over the project's settings, the receive timeout, comments
//! when nothing changed, and booleans sent as strings.

use super::*;

#[laravel::test]
async fn a_builds_visualci_yml_overrides_the_project_settings(app: Application) -> laravel::Result<()> {
    Box::pin(visualci_yml_overrides(app)).await
}

async fn visualci_yml_overrides(app: Application) -> laravel::Result<()> {
    use app::domain::build_settings::BuildSettings;
    use app::domain::snapshots::SnapshotParams;
    use app::models::{Build, Project};
    const TEST: &str = "a_builds_visualci_yml_overrides_the_project_settings";
    let f = fixture().await?;
    let t = &f.project_token;
    let pdfs = format!("{}/pdfs", f.org);
    // The project's own rules apply only to builds without `ignore` in their file.
    let (err, s) = call(
        &app,
        TEST,
        &f.user_token,
        "update_project",
        json!({ "project": pdfs, "ci_mode": "review", "ignore_rules": [{ "snapshots": "**", "json_paths": ["$.project_rule"] }] }),
    )
    .await;
    assert!(!err, "{s}");

    // A rule without a scope is refused, and so is the build.
    let (err, e) = call(
        &app,
        TEST,
        t,
        "create_build",
        json!({ "commit": "abc", "branch": "main", "config": { "ignore": [{ "json_paths": ["$.generated_at"] }] } }),
    )
    .await;
    assert!(err, "{e}");
    assert!(e.to_string().contains("visualci.yml"), "{e}");

    let config = json!({
        "ignore": [{ "snapshots": "api/**", "json_paths": ["$.generated_at"] }],
        "threshold": { "screenshots/**": 0.2 },
        "pdf": { "engine": "mutool", "dpi": 200 },
        "ci_mode": "strict",
    });
    let (err, build) =
        call(&app, TEST, t, "create_build", json!({ "commit": "abc", "branch": "main", "config": config })).await;
    assert!(!err, "{build}");
    let (_, got) = call(&app, TEST, t, "get_build", json!({ "build": "1" })).await;
    assert_eq!(got["config"]["ci_mode"], "strict", "{got}");
    assert_eq!(got["ci_mode"], "strict", "{got}");

    let project = Project::find_or_fail(f.project_id).await?;
    let build = Build::query().filter(Build::project_id.eq(project.id) & Build::number.eq(1)).first().await?.unwrap();
    let text = |name: &str, ignore: Option<Value>| {
        serde_json::from_value::<SnapshotParams>(json!({
            "name": name, "kind": "text", "fingerprint": "c".repeat(64), "sha256": "d".repeat(64), "size": 2,
            "content_type": "application/json", "ignore": ignore,
        }))
        .unwrap()
    };
    let settings = BuildSettings::new(&project, &build).expect("the stored config validates");
    let mut regs = Vec::new();
    for p in [text("api/invoice", Some(json!({ "json_paths": ["$.in_test"] }))), text("other", None)] {
        p.validate().unwrap();
        regs.push(app::domain::snapshots::register(&build, &settings, "test", &p).await?.unwrap().snapshot);
    }
    let applied = |i: usize| serde_json::to_value(settings.applied_rules(&regs[i])).unwrap();
    assert_eq!(
        applied(0),
        json!([
            { "source": "file", "snapshots": "api/**", "json_paths": ["$.generated_at"], "text_patterns": [] },
            { "source": "test", "snapshots": null, "json_paths": ["$.in_test"], "text_patterns": [] },
        ])
    );
    // The file has `ignore`, so the project's rule doesn't apply, and its glob doesn't match `other`.
    assert_eq!(applied(1), json!([]));
    assert_eq!(settings.ci_mode(), "strict");
    assert_eq!(settings.renderer_key("x", None, "v1"), "mutool/200dpi/v1");
    assert_eq!(settings.renderer_key("x", Some("pdfbox"), "v1"), "pdfbox/200dpi/v1");
    let mut shot = regs[1].clone();
    shot.name = "screenshots/home".into();
    assert!((settings.diff_options(&shot).threshold - 0.2).abs() < 1e-9);
    assert!((settings.diff_options(&regs[1]).threshold - project.threshold.unwrap_or(0.0)).abs() < 1e-9);

    // An invalid rule in the test is refused.
    assert!(text("x", Some(json!({ "json_paths": ["$.a["] }))).validate().is_err());

    // Several rules each within the cap but over it together still all apply (each is parsed on its own).
    let many: Vec<String> = (0..150).map(|i| format!("$.k{i}")).collect();
    let (err, s) = call(
        &app,
        TEST,
        &f.user_token,
        "update_project",
        json!({ "project": pdfs, "ignore_rules": [{ "snapshots": "**", "json_paths": many }] }),
    )
    .await;
    assert!(!err, "{s}");

    // The file can tighten the CI mode but not loosen it.
    let (err, s) =
        call(&app, TEST, &f.user_token, "update_project", json!({ "project": pdfs, "ci_mode": "strict" })).await;
    assert!(!err, "{s}");
    let (err, loose) = call(
        &app,
        TEST,
        t,
        "create_build",
        json!({ "commit": "lmn", "branch": "main", "config": { "ci_mode": "review" } }),
    )
    .await;
    assert!(!err, "{loose}");
    let project = Project::find_or_fail(f.project_id).await?;
    let number = i32::try_from(loose["number"].as_i64().unwrap()).unwrap();
    let loose =
        Build::query().filter(Build::project_id.eq(project.id) & Build::number.eq(number)).first().await?.unwrap();
    assert_eq!(BuildSettings::new(&project, &loose).expect("the stored config validates").ci_mode(), "strict");
    assert!(loose.warnings.to_string().contains("is looser than the project's strict"), "{}", loose.warnings);

    // A file that hides more than its base's needs review; one that hides less doesn't.
    let make = |config: Value| {
        let mut b = loose.clone();
        b.config = Some(config);
        b
    };
    let base = make(json!({ "ignore": [{ "snapshots": "api/**", "json_paths": ["$.a"] }], "threshold": 0.1 }));
    let wider = make(json!({ "ignore": [{ "snapshots": "**", "json_paths": ["$.a"] }], "threshold": 0.1 }));
    let higher = make(json!({ "ignore": [{ "snapshots": "api/**", "json_paths": ["$.a"] }], "threshold": 0.3 }));
    let fewer = make(json!({ "ignore": [], "threshold": 0.05 }));
    let (b, w, h, l) = (
        BuildSettings::new(&project, &base).expect("the stored config validates"),
        BuildSettings::new(&project, &wider).expect("the stored config validates"),
        BuildSettings::new(&project, &higher).expect("the stored config validates"),
        BuildSettings::new(&project, &fewer).expect("the stored config validates"),
    );
    assert!(w.hides_more_than(&b));
    assert!(h.hides_more_than(&b));
    assert!(!l.hides_more_than(&b));
    assert!(!b.hides_more_than(&b));
    assert_eq!(b.unmatched_rules(["invoices/show"]).len(), 1);
    assert!(b.unmatched_rules(["api/invoices/show"]).is_empty());

    // A build without a file uses the project's settings.
    call(&app, TEST, t, "create_build", json!({ "commit": "def", "branch": "main" })).await;
    let plain = Build::query().filter(Build::project_id.eq(project.id) & Build::number.eq(3)).first().await?.unwrap();
    let settings = BuildSettings::new(&project, &plain).expect("the stored config validates");
    let other =
        app::domain::snapshots::register(&plain, &settings, "test", &text("other", None)).await?.unwrap().snapshot;
    assert_eq!(settings.ci_mode(), "strict");
    assert_eq!(serde_json::to_value(settings.applied_rules(&other)).unwrap()[0]["source"], "project");
    assert_eq!(settings.renderer_key("x", None, "v1"), format!("{}/{}dpi/v1", project.renderer, project.dpi));
    Ok(())
}

/// The receive timeout is a project setting, 10 to 360 minutes (sc-8896).
#[laravel::test]
async fn the_receive_timeout_is_a_project_setting(app: Application) -> laravel::Result<()> {
    const TEST: &str = "the_receive_timeout_is_a_project_setting";
    let f = fixture().await?;
    let project = format!("{}/pdfs", f.org);
    let (err, s) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": project })).await;
    assert!(!err && s["settings"]["receive_timeout_minutes"] == 60, "60 by default: {s}");
    let (err, s) =
        call(&app, TEST, &f.user_token, "update_project", json!({ "project": project, "receive_timeout_minutes": 45 }))
            .await;
    assert!(!err && s["settings"]["receive_timeout_minutes"] == 45, "{s}");
    for minutes in [9, 361] {
        let (err, s) = call(
            &app,
            TEST,
            &f.user_token,
            "update_project",
            json!({ "project": project, "receive_timeout_minutes": minutes }),
        )
        .await;
        assert!(err, "{minutes}: {s}");
        assert!(s.as_str().unwrap_or_default().contains("receive_timeout_minutes must be 10 to 360 minutes"), "{s}");
    }
    let (_, s) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": project })).await;
    assert_eq!(s["settings"]["receive_timeout_minutes"], 45, "a refused change changes nothing");
    Ok(())
}

/// A pull request where nothing changed gets no comment by default; `comment_when_unchanged` turns that on.
#[laravel::test]
async fn comments_when_nothing_changed_are_off_until_turned_on(app: Application) -> laravel::Result<()> {
    const TEST: &str = "comments_when_nothing_changed_are_off_until_turned_on";
    let f = fixture().await?;
    let project = format!("{}/pdfs", f.org);
    let (err, s) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": project })).await;
    assert!(!err && s["settings"]["comment_when_unchanged"] == false, "off by default: {s}");
    let (err, s) = call(
        &app,
        TEST,
        &f.user_token,
        "update_project",
        json!({ "project": project, "comment_when_unchanged": true }),
    )
    .await;
    assert!(!err && s["settings"]["comment_when_unchanged"] == true, "{s}");
    Ok(())
}

/// An agent whose client cached the tool's schema before a boolean setting existed sends it as a string: `"false"` and
/// `"TRUE"` are read as booleans, and a string that isn't one is still refused, naming what the tool takes.
#[laravel::test]
async fn booleans_sent_as_strings_are_read_as_booleans(app: Application) -> laravel::Result<()> {
    const TEST: &str = "booleans_sent_as_strings_are_read_as_booleans";
    let f = fixture().await?;
    let project = format!("{}/pdfs", f.org);
    let (err, s) = call(
        &app,
        TEST,
        &f.user_token,
        "update_project",
        json!({ "project": project, "review_reminders": "false", "comment_when_unchanged": "TRUE" }),
    )
    .await;
    assert!(!err, "{s}");
    assert_eq!(
        (&s["settings"]["review_reminders"], &s["settings"]["comment_when_unchanged"]),
        (&json!(false), &json!(true))
    );
    let (err, s) =
        call(&app, TEST, &f.user_token, "update_project", json!({ "project": project, "review_reminders": "maybe" }))
            .await;
    let message = s.as_str().unwrap_or_default();
    assert!(err && message.contains("expected a boolean") && message.contains("update_project takes:"), "{s}");
    let (_, s) = call(&app, TEST, &f.user_token, "get_project", json!({ "project": project })).await;
    assert_eq!(s["settings"]["review_reminders"], false, "a refused change changes nothing");
    Ok(())
}
