//! A tolerance for how much of a page may change (`max_changed`, sc-10700): a page whose diff is within it is
//! `within_tolerance`, and its snapshot isn't a change, but it's still shown (in get_snapshot, with its changed
//! pixels). The file's value for a snapshot wins over the project's; a page that changes size always counts; and a
//! file that widens the tolerance hides more than one without it. A screenshot with none set allows a few pixels.

use super::*;

#[laravel::test]
async fn pages_within_max_changed_are_within_tolerance_and_shown(app: Application) -> laravel::Result<()> {
    Box::pin(tolerance(app)).await
}

async fn tolerance(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (_, project, token) = project_with_token().await?;
    let project_id = project.id;
    // The project allows 1% of a page (10 of a 32 × 32 screenshot's 1024 pixels); the file allows charts 2 pixels.
    db::query!("UPDATE projects SET max_changed = '1%' WHERE id = {project_id}").update().await?;
    let config = json!({ "max_changed": { "charts/**": "2px" } });
    let white = png(&[]);
    let names = ["charts/small", "charts/big", "home", "tall"];

    let first = run(&app, &token, "c1", &config, &names.map(|n| (n, white.clone()))).await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");

    // #2: two pixels on a chart are within the file's 2px, three aren't; five on the home page are within the
    // project's 1%; and a page that grew a row is a change whatever the tolerance.
    let (two, three, five) =
        (png(&[(0, 0), (1, 1)]), png(&[(0, 0), (1, 1), (2, 2)]), png(&[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)]));
    let shots = [("charts/small", two), ("charts/big", three), ("home", five), ("tall", sized(SIZE + 1, &[]))];
    let second = run(&app, &token, "c2", &config, &shots).await;
    assert_eq!(second["stats"]["changed"], 2, "{second}");
    for (name, state, page) in [
        ("charts/small", "unchanged", "within_tolerance"),
        ("charts/big", "changed", "changed"),
        ("home", "unchanged", "within_tolerance"),
        ("tall", "changed", "changed"),
    ] {
        let s = snapshot(2, name).await?;
        assert_eq!((s.state.as_str(), page_states(&s).await?), (state, vec![page.to_string()]), "{name}");
    }
    // Shown, never hidden: get_snapshot gives the page's state and its changed pixels.
    let mcp = get_snapshot(&app, &token, 2, "home").await;
    assert_eq!(mcp["pages"][0]["state"], "within_tolerance", "{mcp}");
    assert_eq!(mcp["pages"][0]["changed_pixels"], 5, "{mcp}");
    // With the limit it was within, so a reviewer sees how close it came: 5 changed pixels of the project's 1%.
    assert_eq!(mcp["pages"][0]["max_changed"], "1%", "{mcp}");
    let chart = get_snapshot(&app, &token, 2, "charts/small").await;
    assert_eq!(chart["pages"][0]["max_changed"], "2px", "{chart}");
    // A changed page has none.
    let big = get_snapshot(&app, &token, 2, "charts/big").await;
    assert!(big["pages"][0].get("max_changed").is_none(), "{big}");

    // A file that widens the tolerance hides more than one without it; narrowing it doesn't.
    let with = Build::query().filter(Build::number.eq(1)).first().await?.unwrap();
    let plain = with.clone();
    let (mut without, mut wider) = (with.clone(), with.clone());
    without.config = Some(json!({}));
    wider.config = Some(json!({ "max_changed": { "charts/**": "3px" } }));
    let project = app::models::Project::find_or_fail(project_id).await?;
    let settings = |b: &Build| app::domain::build_settings::BuildSettings::new(&project, b).expect("validates");
    let (with, without, wider) = (settings(&with), settings(&without), settings(&wider));
    // The file's 2px for charts is narrower than the project's 1% in another unit, so it can't be compared: it counts.
    assert!(with.hides_more_than(&without));
    assert!(wider.hides_more_than(&with));
    assert!(!with.hides_more_than(&wider));
    // Removing an entry hides more when its snapshots fall back to a larger tolerance: a broader glob's, or the
    // project's 1% (another unit than the chart's 2px, so it counts as larger).
    let build = |config: Value| {
        let mut b = plain.clone();
        b.config = Some(config);
        b
    };
    let narrow = build(json!({ "max_changed": { "**": "1000px", "charts/**": "2px" } }));
    let broad = build(json!({ "max_changed": "1000px" }));
    let (narrow, broad) = (settings(&narrow), settings(&broad));
    assert!(broad.hides_more_than(&narrow));
    assert!(!narrow.hides_more_than(&broad));
    assert!(without.hides_more_than(&with));
    Ok(())
}

#[laravel::test]
async fn changes_within_the_tolerance_dont_add_up_unseen(app: Application) -> laravel::Result<()> {
    Box::pin(drift(app)).await
}

/// Each build is compared with the image someone saw, not the last one let through: two steps of 2 pixels, each within
/// a 3px tolerance, are a change at the second (4 pixels from the approved image).
async fn drift(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (_, _, token) = project_with_token().await?;
    let config = json!({ "max_changed": "3px" });
    run(&app, &token, "c1", &config, &[("chart", png(&[]))]).await;
    let two = run(&app, &token, "c2", &config, &[("chart", png(&[(0, 0), (1, 1)]))]).await;
    assert_eq!(two["review_state"], "auto_approved", "{two}");
    assert_eq!(page_states(&snapshot(2, "chart").await?).await?, vec!["within_tolerance"]);
    // 2 more pixels: 4 from the approved image, though only 2 from build #2's.
    let three = run(&app, &token, "c3", &config, &[("chart", png(&[(0, 0), (1, 1), (2, 2), (3, 3)]))]).await;
    assert_eq!(snapshot(3, "chart").await?.state, "changed", "{three}");
    Ok(())
}

#[laravel::test]
async fn max_changed_counts_only_the_pixels_the_masks_and_threshold_leave(app: Application) -> laravel::Result<()> {
    Box::pin(after_masks_and_threshold(app)).await
}

/// A white 32 × 32 screenshot with these pixels black and these a faint grey (5 levels off white).
fn marked(black: &[(u32, u32)], faint: &[(u32, u32)]) -> Vec<u8> {
    let mut image = image::RgbaImage::from_pixel(SIZE, SIZE, image::Rgba([255, 255, 255, 255]));
    for &(x, y) in faint {
        image.put_pixel(x, y, image::Rgba([250, 250, 250, 255]));
    }
    for &(x, y) in black {
        image.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
    }
    let mut bytes = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).expect("a PNG encodes");
    bytes
}

async fn after_masks_and_threshold(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (_, _, token) = project_with_token().await?;
    // 2 pixels may change. The masked snapshots leave out an 8 × 4 rectangle at the top left; the faint ones have a
    // threshold that lets a faint grey pass, and everything else compares exactly.
    let config = json!({
        "max_changed": "2px",
        "threshold": { "faint/**": 0.1, "**": 0 },
        "ignore": [{ "snapshots": "masked/**", "rects": [{ "x": 0, "y": 0, "width": 8, "height": 4 }] }],
    });
    let names = ["masked/two", "masked/three", "faint/two", "faint/three", "exact"];
    let first = run(&app, &token, "c1", &config, &names.map(|n| (n, png(&[])))).await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");

    // Ten changed pixels inside the mask (or faint, under the threshold) don't count towards the 2: only the black
    // pixels outside do. Three faint pixels where the threshold is 0 all count.
    let ten: Vec<(u32, u32)> = (0..8).map(|x| (x, 0)).chain([(0, 1), (1, 1)]).collect();
    let (two, three) = (vec![(20, 20), (21, 21)], vec![(20, 20), (21, 21), (22, 22)]);
    let shots = [
        ("masked/two", marked(&[ten.clone(), two.clone()].concat(), &[])),
        ("masked/three", marked(&[ten.clone(), three.clone()].concat(), &[])),
        ("faint/two", marked(&two, &ten)),
        ("faint/three", marked(&three, &ten)),
        ("exact", marked(&[], &[(10, 10), (11, 11), (12, 12)])),
    ];
    let second = run(&app, &token, "c2", &config, &shots).await;
    for (name, state, page, pixels) in [
        ("masked/two", "unchanged", "within_tolerance", 2),
        ("masked/three", "changed", "changed", 3),
        ("faint/two", "unchanged", "within_tolerance", 2),
        ("faint/three", "changed", "changed", 3),
        ("exact", "changed", "changed", 3),
    ] {
        let s = snapshot(2, name).await?;
        assert_eq!((s.state.as_str(), page_states(&s).await?), (state, vec![page.to_string()]), "{name}: {second}");
        let mcp = get_snapshot(&app, &token, 2, name).await;
        assert_eq!(mcp["pages"][0]["changed_pixels"], pixels, "{name}: {mcp}");
    }
    Ok(())
}

#[laravel::test]
async fn screenshots_allow_a_few_pixels_unless_a_tolerance_is_set(app: Application) -> laravel::Result<()> {
    Box::pin(default_tolerance(app)).await
}

/// With no `max_changed` anywhere, a screenshot may change a few pixels (the specks a GPU leaves in one render and not
/// the next: antvis/l7's map, Dec 2026), shown as within the default; five pixels are a change; and a tolerance set to
/// 0px counts the one pixel again.
async fn default_tolerance(app: Application) -> laravel::Result<()> {
    fixtures::blob_store().await?;
    let (_, _, token) = project_with_token().await?;
    let none = json!({});
    let names = ["speck", "five", "strict"];
    let first = run(&app, &token, "c1", &none, &names.map(|n| (n, png(&[])))).await;
    assert_eq!(first["review_state"], "auto_approved", "{first}");

    let five: Vec<(u32, u32)> = (0..5).map(|i| (i, i)).collect();
    let shots = [("speck", png(&[(9, 9)])), ("five", png(&five)), ("strict", png(&[(9, 9)]))];
    let strict = json!({ "max_changed": { "strict": "0px" } });
    let second = run(&app, &token, "c2", &strict, &shots).await;
    for (name, state, page) in
        [("speck", "unchanged", "within_tolerance"), ("five", "changed", "changed"), ("strict", "changed", "changed")]
    {
        let s = snapshot(2, name).await?;
        assert_eq!((s.state.as_str(), page_states(&s).await?), (state, vec![page.to_string()]), "{name}: {second}");
    }
    // Said on the snapshot: the default's 4px, marked as the default rather than a setting.
    let speck = get_snapshot(&app, &token, 2, "speck").await;
    assert_eq!(speck["pages"][0]["max_changed"], "4px", "{speck}");
    assert_eq!(speck["pages"][0]["max_changed_default"], true, "{speck}");
    assert_eq!(speck["pages"][0]["changed_pixels"], 1, "{speck}");
    Ok(())
}
