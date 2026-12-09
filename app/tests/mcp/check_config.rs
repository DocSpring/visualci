//! check_config: a visualci.yml checked over MCP gives the same answer as `visualci config check`, from the same
//! parser. Both read visualci-core's bad files and their errors (crates/visualci-core/tests/fixtures/config-errors).

use super::*;

#[laravel::test]
async fn check_config_gives_the_same_errors_as_the_cli(app: Application) -> laravel::Result<()> {
    const TEST: &str = "check_config_gives_the_same_errors_as_the_cli";
    let f = fixture().await?;
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/visualci-core/tests/fixtures/config-errors");
    let expected: std::collections::BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json"))?)?;
    assert!(expected.len() >= 8, "the shared bad files: {expected:?}");
    for (name, message) in &expected {
        let text = std::fs::read_to_string(dir.join(format!("{name}.yml")))?;
        // A project token can check a file too: it names no project
        let args = json!({ "text": text, "path": "ci/visualci.yml" });
        let (err, answer) = call_named(&app, TEST, name, &f.project_token, "check_config", args).await;
        assert!(!err, "{name}: {answer}");
        assert_eq!(answer["valid"], false, "{name}: {answer}");
        assert_eq!(answer["path"], "ci/visualci.yml");
        assert_eq!(answer["error"], message.as_str(), "{name}");
    }

    let valid = "project: acme/web\nuploads:\n  - path: screenshots\n    prefix: screenshots\nthreshold:\n  \"screenshots/**\": 0.1\n";
    let (err, answer) = call_named(&app, TEST, "valid", &f.user_token, "check_config", json!({ "text": valid })).await;
    assert!(!err, "{answer}");
    assert_eq!(answer["valid"], true);
    assert_eq!(answer["path"], "visualci.yml", "the default path");
    assert_eq!(answer["config"]["uploads"][0]["prefix"], "screenshots");
    assert!(answer.get("error").is_none());

    Ok(())
}
