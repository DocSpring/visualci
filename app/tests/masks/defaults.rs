//! The per-kind defaults: in a project that sets no threshold or anti-aliasing setting, a screenshot is compared at
//! 0.05 with anti-aliasing ignored, so a faint shade and an anti-aliased edge aren't changes, and a PDF's pages
//! exactly. visualci.yml's `threshold` and `anti_aliasing` by glob win over the defaults, get_snapshot and get_build
//! say what each snapshot was compared with and where it came from, and a file that newly ignores anti-aliasing hides
//! more than its base.

use super::*;

/// White with a black bar at x 8 to 13, and these pixels painted.
fn bar(painted: &[(u32, u32, u8)]) -> Vec<u8> {
    let mut image = image::RgbaImage::from_pixel(SIZE, SIZE, image::Rgba([255, 255, 255, 255]));
    for y in 0..SIZE {
        for x in 8..14 {
            image.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
        }
    }
    for &(x, y, grey) in painted {
        image.put_pixel(x, y, image::Rgba([grey, grey, grey, 255]));
    }
    encode(&image)
}

#[laravel::test]
async fn screenshots_default_to_0_05_with_anti_aliasing_ignored(app: Application) -> laravel::Result<()> {
    Box::pin(defaults(app)).await
}

async fn defaults(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (_, project, token) = project_with_token().await?;
    let project_id = project.id;
    // Unset, as a project made today starts
    db::query!("UPDATE projects SET threshold = NULL, ignore_anti_aliasing = NULL WHERE id = {project_id}")
        .update()
        .await?;
    // Charts are compared exactly and count anti-aliasing, by the file's globs (and no pixels are let through: a
    // screenshot's default tolerance would pass the one-pixel edge)
    let config =
        json!({ "threshold": { "charts/**": 0 }, "anti_aliasing": { "charts/**": "count" }, "max_changed": "0px" });
    let first = run(&app, &token, "c1", &config, &[("home", bar(&[])), ("charts/line", bar(&[]))]).await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");

    // #2: a shade 5 grey levels off in the white, and the bar's left edge a grey between black and white (as a
    // renderer anti-aliases it)
    let faint = bar(&[(2, 2, 250), (8, 10, 128)]);
    let second = run(&app, &token, "c2", &config, &[("home", faint.clone()), ("charts/line", faint)]).await;
    assert_eq!(second["stats"]["changed"], 1, "{second}");
    assert_eq!(snapshot(2, "home").await?.state, "unchanged");
    assert_eq!(snapshot(2, "charts/line").await?.state, "changed");

    let home = get_snapshot(&app, &token, 2, "home").await;
    assert_eq!(
        home["diff_options"],
        json!({ "threshold": 0.05, "threshold_from": "default", "ignore_anti_aliasing": true,
                "anti_aliasing_from": "default" }),
        "{home}"
    );
    let chart = get_snapshot(&app, &token, 2, "charts/line").await;
    assert_eq!(chart["pages"][0]["changed_pixels"], 2, "{chart}");
    assert_eq!(
        chart["diff_options"],
        json!({ "threshold": 0.0, "threshold_from": "visualci.yml", "ignore_anti_aliasing": false,
                "anti_aliasing_from": "visualci.yml" }),
        "{chart}"
    );
    // get_build lists the changes, and what they were compared with
    let build = tool(&app, &token, "get_build", json!({ "build": "2" })).await;
    assert_eq!(
        build["diff_options"],
        json!([{ "kind": "image", "threshold": 0.0, "threshold_from": "visualci.yml", "ignore_anti_aliasing": false,
                 "anti_aliasing_from": "visualci.yml", "snapshots": 1 }]),
        "{build}"
    );

    // A PDF's pages are exact by default; a project's own setting wins over the default, and the snapshot's own
    // (from the upload) over everything
    let with = Build::query().filter(Build::number.eq(2)).first().await?.unwrap();
    let project = app::models::Project::find_or_fail(project_id).await?;
    let settings = app::domain::build_settings::BuildSettings::new(&project, &with).expect("validates");
    let mut pdf = snapshot(2, "home").await?;
    pdf.kind = "document".into();
    let effective = settings.effective(&pdf);
    assert_eq!(
        effective.to_json(),
        json!({ "threshold": 0.0, "threshold_from": "default",
        "ignore_anti_aliasing": false, "anti_aliasing_from": "default" })
    );
    let mut own = snapshot(2, "charts/line").await?;
    own.threshold = Some(0.2);
    assert_eq!(settings.effective(&own).to_json()["threshold_from"], "snapshot");
    let mut exact = project.clone();
    (exact.threshold, exact.ignore_anti_aliasing) = (Some(0.1), Some(false));
    let settings = app::domain::build_settings::BuildSettings::new(&exact, &with).expect("validates");
    let home = snapshot(2, "home").await?;
    assert_eq!(
        settings.effective(&home).to_json(),
        json!({ "threshold": 0.1, "threshold_from": "project",
        "ignore_anti_aliasing": false, "anti_aliasing_from": "project" })
    );

    // A file that newly ignores anti-aliasing hides more than its base, which counted it; counting it hides nothing
    let build = |config: Value| {
        let mut b = with.clone();
        b.config = Some(config);
        b
    };
    let (ignores, counts, none) = (
        build(json!({ "anti_aliasing": { "**": "ignore" } })),
        build(json!({ "anti_aliasing": "count" })),
        build(json!({})),
    );
    let settings = |b: &Build| app::domain::build_settings::BuildSettings::new(&exact, b).expect("validates");
    let (ignores, counts, none) = (settings(&ignores), settings(&counts), settings(&none));
    assert!(ignores.hides_more_than(&none));
    assert!(ignores.hides_more_than(&counts));
    assert!(!counts.hides_more_than(&none));
    assert!(!none.hides_more_than(&ignores));

    // An organization made now has no threshold for new projects, and its projects start with the defaults
    let ada =
        create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada-defaults@example.com", staff: false })
            .await?;
    let slug = app::auth::orgs::create_org(&ada, "fresh-defaults", "Fresh").await?;
    let fresh = app::models::Organization::query().filter(app::models::Organization::slug.eq(slug)).first().await?;
    let fresh = fresh.expect("the organization");
    assert_eq!(fresh.project_threshold, None);
    let Ok(made) = app::domain::projects::create(fresh.id, "web", "Web").await? else { panic!("not created") };
    assert_eq!((made.threshold, made.ignore_anti_aliasing), (None, None));
    Ok(())
}
