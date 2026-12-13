//! Finding and reading `visualci.yml`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use visualci_core::config::{Config, FILE_NAMES};

/// A config file and what it says.
pub struct Found {
    pub path: PathBuf,
    pub config: Config,
    /// Top-level keys this CLI doesn't know, as written (`visualci_core::config_keys`): from a newer VisualCI, sent
    /// with the build for a server that knows them.
    pub newer: serde_json::Map<String, serde_json::Value>,
}

impl Found {
    /// The directory the file's relative paths start from.
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    /// The config a build sends: what this CLI read, with the keys it doesn't know as written.
    ///
    /// # Errors
    /// When the config can't be written as JSON.
    pub fn sent(&self) -> Result<serde_json::Value> {
        let mut value = serde_json::to_value(&self.config)?;
        if let Some(o) = value.as_object_mut() {
            o.extend(self.newer.clone());
        }
        Ok(value)
    }

    /// The one-line warning for keys this CLI doesn't know, or `None`.
    pub fn newer_warning(&self) -> Option<String> {
        let keys: Vec<String> = self.newer.keys().map(|k| format!("\"{k}\"")).collect();
        let (s, it) = if keys.len() == 1 { ("", "it") } else { ("s", "them") };
        let file =
            self.path.file_name().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into());
        (!keys.is_empty()).then(|| {
            format!(
                "{file}: unknown key{s} {} (CLI {}); sent as written, upgrade the CLI if the server doesn't know {it} either",
                keys.join(", "),
                env!("CARGO_PKG_VERSION")
            )
        })
    }
}

/// The nearest config file from `start` up, stopping at the repository's root (the directory with `.git`).
pub fn find(start: &Path) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        if let Some(p) = FILE_NAMES.iter().map(|n| d.join(n)).find(|p| p.is_file()) {
            return Some(p);
        }
        if d.join(".git").exists() {
            return None;
        }
        dir = d.parent();
    }
    None
}

/// Read and validate a config file.
///
/// # Errors
/// When it can't be read, isn't valid YAML, or breaks a rule; the message names the file.
pub fn load(path: &Path) -> Result<Config> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text).with_context(|| path.display().to_string())
}

/// Parse and validate a config file's text.
///
/// # Errors
/// When it isn't valid YAML or breaks a rule.
pub fn parse(text: &str) -> Result<Config> {
    Config::from_yaml(text).map_err(explained)
}

/// A config error, with how to update the CLI when it names a field this CLI doesn't know: a typo, or a field from a
/// newer release.
fn explained(message: String) -> anyhow::Error {
    if message.contains("unknown field") {
        anyhow::anyhow!(
            "{message}\n(a misspelt field, or one this CLI ({}) is too old to know: see \
             https://visualci.com/docs/reference/config/ for the fields, and update the CLI by pinning a newer \
             VISUALCI_VERSION)",
            env!("CARGO_PKG_VERSION")
        )
    } else {
        anyhow::Error::msg(message)
    }
}

/// Read a config file for a run: as [`load`], but a top-level key this CLI doesn't know is set aside to send as
/// written rather than failing the run. `visualci config check` stays strict, as the server's `check_config` is.
///
/// # Errors
/// When it can't be read, isn't valid YAML, or breaks a rule; the message names the file.
pub fn load_for_run(path: &Path) -> Result<Found> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let (config, newer) =
        visualci_core::config_keys::from_yaml(&text).map_err(explained).with_context(|| path.display().to_string())?;
    Ok(Found { path: path.to_path_buf(), config, newer })
}

/// The config file for this run: `$VISUALCI_CONFIG`, else the nearest one from the working directory up.
///
/// # Errors
/// When the file exists but is invalid, or `$VISUALCI_CONFIG` names a file that doesn't exist.
pub fn discover() -> Result<Option<Found>> {
    let path = match std::env::var_os("VISUALCI_CONFIG").filter(|v| !v.is_empty()) {
        Some(p) => Some(PathBuf::from(p)),
        None => find(&std::env::current_dir()?),
    };
    path.map(|path| load_for_run(&path)).transpose()
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_release_examples_in_the_docs_are_yaml_that_run_visualci_release() {
        // Shown in frontend/content/docs/gallery/versions.md.
        for text in [
            include_str!("../examples/release/github-actions.yml"),
            include_str!("../examples/release/circleci.yml"),
            include_str!("../examples/release/gitlab-ci.yml"),
        ] {
            let _: serde_json::Value = serde_norway::from_str(text).unwrap();
            assert!(text.contains("visualci release"));
        }
    }

    #[test]
    fn config_check_gives_each_bad_files_error_as_check_config_does() {
        // The same files and answers as visualci-core's config_errors test and the MCP server's check_config test
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../visualci-core/tests/fixtures/config-errors");
        let expected: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap()).unwrap();
        for (name, message) in &expected {
            let path = dir.join(format!("{name}.yml"));
            let printed = format!("{:#}", load(&path).expect_err(name));
            // An unknown field adds a second line: how to update the CLI
            assert_eq!(printed.lines().next(), Some(format!("{}: {message}", path.display()).as_str()), "{name}");
        }
    }

    #[test]
    fn the_laptop_gallery_example_in_the_docs_is_valid() {
        // Shown in frontend/content/docs/gallery/without-ci.md.
        let config = parse(include_str!("../examples/gallery-laptop/visualci.yml")).unwrap();
        let gallery = config.gallery.unwrap();
        assert_eq!(gallery.environment(), "laptop");
        assert_eq!(gallery.group_of("billing/1440-light").map(|g| g.name.as_str()), Some("App"));
    }
    use super::*;

    #[test]
    fn parses_yaml() {
        let c = parse(
            r#"
project: docspring/pdf-acceptance
ignore:
  - snapshots: "api/invoices/**"
    json_paths: ["$.generated_at", "$.items[*].id"]
  - snapshots: "emails/*.html"
    text_patterns: ['Sent \d{4}-\d{2}-\d{2}']
threshold:
  "screenshots/**": 0.1
  "pdfs/**": 0
pdf: { engine: pdfbox, dpi: 140 }
ci_mode: review
uploads:
  - path: spec/artifacts
  - from: auto
    path: src
"#,
        )
        .unwrap();
        assert_eq!(c.ignore.as_ref().unwrap()[1].text_patterns, vec![r"Sent \d{4}-\d{2}-\d{2}"]);
        assert_eq!(c.threshold_for("pdfs/a"), Some(0.0));
        assert_eq!(c.uploads[1].from.as_deref(), Some("auto"));
        assert_eq!(parse("  \n").unwrap(), Config::default());
    }

    #[test]
    fn an_unknown_field_says_the_cli_may_be_too_old() {
        let e = parse("galery:\n  groups: []\n").unwrap_err().to_string();
        assert!(e.contains("unknown field `galery`"), "{e}");
        assert!(e.contains("too old to know") && e.contains(env!("CARGO_PKG_VERSION")), "{e}");
    }

    #[test]
    fn a_run_sends_a_key_this_cli_doesnt_know_and_says_so_in_one_line() {
        let dir = std::env::temp_dir().join(format!("visualci-newer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("visualci.yml");
        std::fs::write(&path, "threshold: 0.1\nzeta:\n  on: true\n").unwrap();
        let found = load_for_run(&path).unwrap();
        assert_eq!(found.sent().unwrap(), serde_json::json!({ "threshold": 0.1, "zeta": { "on": true } }));
        let warning = found.newer_warning().unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let expected = format!(
            "visualci.yml: unknown key \"zeta\" (CLI {version}); sent as written, upgrade the CLI if the server doesn't know it either"
        );
        assert_eq!(warning, expected);
        assert!(load(&path).is_err(), "config check stays strict");
        std::fs::write(&path, "pdf:\n  zeta: 1\n").unwrap();
        assert!(format!("{:#}", load_for_run(&path).err().unwrap()).contains("too old to know"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reports_errors() {
        let e = parse("ignore:\n  - json_paths: [\"$.a\"]\n").unwrap_err().to_string();
        assert!(e.contains("snapshots"), "{e}");
        let e = parse("thresold: 0.1\n").unwrap_err().to_string();
        assert!(e.contains("unknown field"), "{e}");
        let e = parse("threshold: 3\n").unwrap_err().to_string();
        assert!(e.contains("between 0 and 1"), "{e}");
    }

    /// visualci.com/visualci.schema.json is this file; regenerate it with
    /// `visualci config schema > frontend/public/visualci.schema.json`.
    #[test]
    fn the_published_schema_is_current() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../frontend/public/visualci.schema.json");
        let published: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(published, Config::json_schema(), "regenerate visualci.schema.json with `visualci config schema`");
    }

    #[test]
    fn finds_the_nearest_file_inside_the_repository() {
        let root = std::env::temp_dir().join(format!("visualci-config-{}", std::process::id()));
        let nested = root.join("repo/a/b");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(root.join("repo/.git")).unwrap();
        // Above the repository: never used.
        std::fs::write(root.join("visualci.yml"), "").unwrap();
        assert_eq!(find(&nested), None);
        std::fs::write(root.join("repo/.visualci.yml"), "").unwrap();
        assert_eq!(find(&nested), Some(root.join("repo/.visualci.yml")));
        std::fs::write(root.join("repo/a/visualci.yml"), "").unwrap();
        assert_eq!(find(&nested), Some(root.join("repo/a/visualci.yml")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
