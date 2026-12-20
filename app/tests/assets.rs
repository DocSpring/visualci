//! The web app's built assets across a rollout (`http::assets`): a pod serves another build's asset from the store,
//! once that build's pod has copied its assets there, and a name nobody copied is still a 404, counted.

use app::http::assets;
use app::testing::fixtures;
use laravel::testing::prelude::*;

#[laravel::test]
async fn another_builds_asset_comes_from_the_store(app: Application) -> laravel::Result<()> {
    // The other build's public/assets, with a name no other test uses (the bucket is shared)
    let id =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos().to_string();
    let dir = tempfile::tempdir().map_err(|e| laravel::Error::msg(e.to_string()))?;
    let name = format!("main-{id}.css");
    std::fs::write(dir.path().join(&name), "body{color:red}").map_err(|e| laravel::Error::msg(e.to_string()))?;
    std::fs::write(dir.path().join(".hidden"), "no").map_err(|e| laravel::Error::msg(e.to_string()))?;
    let store = fixtures::blob_store().await?;
    assert_eq!(assets::publish_from(&store, dir.path()).await?, 1);
    // Already there with the same size: not written again
    assert_eq!(assets::publish_from(&store, dir.path()).await?, 0);
    // Many at once, after one listing: each written, and none again
    for n in 0..20 {
        std::fs::write(dir.path().join(format!("chunk-{id}-{n}.js")), format!("export const n={n}"))
            .map_err(|e| laravel::Error::msg(e.to_string()))?;
    }
    assert_eq!(assets::publish_from(&store, dir.path()).await?, 20);
    assert_eq!(assets::publish_from(&store, dir.path()).await?, 0);
    // A file there at another size (a copy cut off) is written again
    std::fs::write(dir.path().join(&name), "body{color:blue;}").map_err(|e| laravel::Error::msg(e.to_string()))?;
    assert_eq!(assets::publish_from(&store, dir.path()).await?, 1);
    std::fs::write(dir.path().join(&name), "body{color:red}").map_err(|e| laravel::Error::msg(e.to_string()))?;
    assert_eq!(assets::publish_from(&store, dir.path()).await?, 1);

    // The boot's check after copying: every asset the build's page names is in the store
    let page = format!(
        r#"<link rel="stylesheet" href="/assets/{name}"><script type="module" src="/assets/chunk-{id}-3.js"></script>"#
    );
    assert_eq!(assets::named_in(&page), vec![format!("chunk-{id}-3.js"), name.clone()]);
    assert!(assets::missing_from_store(&store, &page).await?.is_empty());
    let unpublished = format!(r#"<script src="/assets/never-{id}.js"></script>"#);
    assert_eq!(assets::missing_from_store(&store, &unpublished).await?, vec![format!("never-{id}.js")]);

    let (missing, from_store) = assets::counts();
    app.get(format!("/assets/{name}"))
        .await
        .assert_ok()
        .assert_see("body{color:red}")
        .assert_header("content-type", "text/css; charset=utf-8")
        .assert_header("cache-control", "public, max-age=31536000, immutable");
    assert!(assets::counts().1 > from_store);

    // Nobody's asset: a 404, never the app's page, and never cached for long
    let gone = app.get(format!("/assets/gone-{id}.js")).await;
    gone.assert_status(404).assert_header("cache-control", "no-store");
    assert!(assets::counts().0 > missing);
    // Asked again soon after, it's still a 404 (from the pod's memory of the miss, not another store read)
    app.get(format!("/assets/gone-{id}.js")).await.assert_status(404).assert_header("cache-control", "no-store");
    app.get("/assets/.hidden").await.assert_status(404);
    // A crawler's guesses from the scripts' text: 404s, never counted as a build's missing file
    let (missing, _) = assets::counts();
    for junk in ["%7Bforge.pr_url%7D", "%7BsignIn%7D", "signIn", "webhooks.js"] {
        app.get(format!("/assets/{junk}")).await.assert_status(404);
    }
    assert_eq!(assets::counts().0, missing, "a crawler's guesses counted as missing assets");
    Ok(())
}

#[test]
fn only_a_build_files_name_is_a_key() {
    assert_eq!(assets::key("Landing-CTUOUXBp.js").as_deref(), Some("assets/Landing-CTUOUXBp.js"));
    for bad in ["", ".env", "a/b.js", "..", "a b.js", "x?y.js"] {
        assert_eq!(assets::key(bad), None, "{bad}");
    }
    assert_eq!(assets::content_type("main-yhzVbDoR.css"), "text/css; charset=utf-8");
    for name in ["Landing-CTUOUXBp.js", "picker-foot-Ab_d-234.css", "shared-0a1b2c3d.js"] {
        assert!(assets::hashed(name), "{name}");
    }
    for name in ["{forge.pr_url}", "signIn", "webhooks.js", "-CTUOUXBp.js", "Landing-abc.js", "Landing-CTUOUXBp"] {
        assert!(!assets::hashed(name), "{name}");
    }
    assert!(assets::counts_as_missing("shared-0a1b2c3d.js"));
    for name in ["shared-BLXQ4ufn.js.map", "Landing-DCx1D60u.css.map", "signIn"] {
        assert!(!assets::counts_as_missing(name), "{name}");
    }
    assert_eq!(assets::content_type("font.WOFF2"), "font/woff2");
}
