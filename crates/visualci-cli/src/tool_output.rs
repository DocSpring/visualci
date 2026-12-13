//! What a remote tool call prints: its text made readable, its images saved, and a download's summary.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// An object without its null fields: the MCP tools take a missing argument as its default.
pub(crate) fn without_nulls(mut value: serde_json::Value) -> serde_json::Value {
    if let Some(map) = value.as_object_mut() {
        map.retain(|_, v| !v.is_null());
    }
    value
}

/// What `build download` unpacked: "12 snapshots (10 changed, 2 added), 37 files, 4.2 MB into visualci-build-7/".
pub(crate) fn download_summary(download: &serde_json::Value, dir: &Path, files: usize) -> String {
    let summary = &download["summary"];
    let snapshots = summary["snapshots"].as_u64().unwrap_or(0);
    let by_state: Vec<String> = summary["by_state"]
        .as_object()
        .map(|m| m.iter().map(|(state, n)| format!("{n} {state}")).collect())
        .unwrap_or_default();
    let states = if by_state.is_empty() { String::new() } else { format!(" ({})", by_state.join(", ")) };
    #[allow(clippy::cast_precision_loss)]
    let mb = download["bytes"].as_u64().unwrap_or(0) as f64 / 1_000_000.0;
    let plural = if snapshots == 1 { "" } else { "s" };
    format!(
        "{snapshots} snapshot{plural}{states}, {files} files, {mb:.1} MB compressed, into {}/ (manifest.json lists them)",
        dir.display()
    )
}

/// Print an MCP tool's result: each text as it is, and each image saved in `save_images` (or a note that it can be),
/// or with `json` the whole result. Exits 1 when the tool refused the call.
pub(crate) fn print_tool_result(result: &serde_json::Value, json: bool, save_images: Option<&Path>) -> Result<()> {
    if json {
        if let Some(dir) = save_images {
            save_tool_images(result, dir)?;
        }
        println!("{}", serde_json::to_string_pretty(result)?);
    } else {
        let saved = match save_images {
            Some(dir) => save_tool_images(result, dir)?,
            None => vec![],
        };
        let mut images = 0;
        for item in result["content"].as_array().into_iter().flatten() {
            match item["type"].as_str() {
                Some("text") => println!("{}", readable(item["text"].as_str().unwrap_or_default())),
                Some("image") => {
                    match saved.get(images) {
                        Some(path) => println!("  saved {}", path.display()),
                        None => println!("  (an image: --save-images DIR saves it)"),
                    }
                    images += 1;
                }
                _ => {}
            }
        }
    }
    if result["isError"] == true {
        std::process::exit(1);
    }
    Ok(())
}

/// A tool's text as it is, or indented when it's a JSON object or array (`list_builds` and `get_build` send theirs on one
/// line).
pub(crate) fn readable(text: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) if value.is_object() || value.is_array() => {
            serde_json::to_string_pretty(&value).unwrap_or_else(|_| text.to_string())
        }
        _ => text.to_string(),
    }
}

/// Save a tool result's images in `dir`, each named by its number and the text before it ("Page 2 (changed), diff:"
/// becomes `02-page-2-changed-diff.png`). Returns their paths in order.
pub(crate) fn save_tool_images(result: &serde_json::Value, dir: &Path) -> Result<Vec<PathBuf>> {
    use base64::Engine as _;
    let mut paths = vec![];
    let mut label = String::new();
    for item in result["content"].as_array().into_iter().flatten() {
        match item["type"].as_str() {
            Some("text") => label = item["text"].as_str().unwrap_or_default().to_string(),
            Some("image") => {
                std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
                let ext = if item["mimeType"] == "image/jpeg" { "jpg" } else { "png" };
                let name = image_file_name(paths.len() + 1, &label, ext);
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(item["data"].as_str().unwrap_or_default())
                    .context("reading an image from the result")?;
                let path = dir.join(name);
                std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
                paths.push(path);
                label.clear();
            }
            _ => {}
        }
    }
    Ok(paths)
}

/// `02-page-2-changed-diff.png` for the second image after "Page 2 (changed), diff:". A long text (not a label) gives
/// just the number.
pub(crate) fn image_file_name(number: usize, label: &str, ext: &str) -> String {
    let slug: String = if label.len() > 120 { String::new() } else { label.to_ascii_lowercase() }
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    if slug.is_empty() { format!("{number:02}.{ext}") } else { format!("{number:02}-{slug}.{ext}") }
}

#[cfg(test)]
#[path = "tool_output_tests.rs"]
mod tests;

/// `visualci build tool`: `arguments` (a JSON object, default `{}`) for the tool `name`.
///
/// # Errors
/// When `arguments` isn't a JSON object.
fn tool_arguments(name: &str, arguments: Option<&str>) -> Result<serde_json::Value> {
    let value: serde_json::Value = match arguments.map(str::trim).filter(|a| !a.is_empty()) {
        None => serde_json::json!({}),
        Some(text) => serde_json::from_str(text).map_err(|e| {
            anyhow::anyhow!("{name}'s arguments aren't JSON ({e}): pass one object, such as '{{\"build\": 12}}'")
        })?,
    };
    anyhow::ensure!(value.is_object(), "{name}'s arguments are one JSON object, such as '{{\"build\": 12}}'");
    Ok(value)
}

/// `visualci build tool`: call `name` with `arguments` and print its result as the other review commands do.
///
/// # Errors
/// When the arguments aren't one JSON object, or the call fails.
pub(crate) fn call(
    client: &crate::client::Client,
    name: &str,
    arguments: Option<&str>,
    json: bool,
    save_images: Option<&Path>,
) -> Result<()> {
    print_tool_result(&client.tool(name, tool_arguments(name, arguments)?)?, json, save_images)
}

#[cfg(test)]
mod tool_arguments_tests {
    #[test]
    fn a_tools_arguments_are_one_json_object() {
        assert_eq!(super::tool_arguments("whoami", None).unwrap(), serde_json::json!({}));
        assert_eq!(super::tool_arguments("get_build", Some(r#"{"build": 12}"#)).unwrap()["build"], 12);
        let e = super::tool_arguments("get_build", Some("build=12")).unwrap_err().to_string();
        assert!(e.starts_with("get_build's arguments aren't JSON"), "{e}");
        assert!(super::tool_arguments("get_build", Some("[12]")).is_err());
    }
}
