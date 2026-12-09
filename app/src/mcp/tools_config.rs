//! The MCP server's tools ([`super::VisualCi`]), part of them: checking a visualci.yml before it's committed.

use super::*;
use schemars::JsonSchema;
use serde::Deserialize;

/// The most visualci.yml text `check_config` reads.
const MAX_TEXT: usize = 256 * 1024;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CheckConfigArgs {
    /// The file's text, as it is.
    pub text: String,
    /// Its path in the repository, named in the answer. Default `visualci.yml`.
    #[serde(default)]
    pub path: Option<String>,
}

#[tool_router(router = config_tools, vis = "pub(super)")]
impl VisualCi {
    #[tool(
        description = "Check a visualci.yml before committing it, with the same parser and messages as `visualci config check`, so there's no CLI to install: `valid`, then `error` (with its line for YAML that doesn't parse or a field it doesn't know) or `config`, what the file sets. Needs no project.",
        annotations(
            title = "Check visualci.yml",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn check_config(&self, Parameters(args): Parameters<CheckConfigArgs>) -> Result<CallToolResult, ErrorData> {
        let path = args.path.filter(|p| !p.trim().is_empty()).unwrap_or_else(|| "visualci.yml".to_string());
        if args.text.len() > MAX_TEXT {
            return Ok(tool_error(format!(
                "{path} is {} KB: check_config reads at most 256 KB",
                args.text.len() / 1024
            )));
        }
        Ok(structured(match visualci_core::config::Config::from_yaml(&args.text) {
            Ok(config) => json!({ "path": path, "valid": true, "config": config }),
            Err(error) => json!({ "path": path, "valid": false, "error": error }),
        }))
    }
}
