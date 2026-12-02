//! Project settings the domain reads.

use visualci_core::config::ScopedIgnoreRule;

use crate::models::Project;

/// The project's default ignore rules for text snapshots, each scoped to a snapshot glob. A build's `visualci.yml`
/// replaces them when it has `ignore`. A stored rule that no longer reads is skipped on its own.
#[must_use]
pub fn ignore_rules(project: &Project) -> Vec<ScopedIgnoreRule> {
    let serde_json::Value::Array(items) = &project.ignore_rules else { return vec![] };
    items
        .iter()
        .filter_map(|v| {
            serde_json::from_value::<ScopedIgnoreRule>(v.clone())
                .inspect_err(
                    |e| tracing::warn!(project = project.id, rule = %v, error = %e, "skipping a stored ignore rule"),
                )
                .ok()
        })
        .collect()
}

/// Diff options for a snapshot, from its own overrides or the project's defaults.
#[must_use]
pub fn diff_options(
    project: &Project,
    threshold: Option<f64>,
    ignore_anti_aliasing: Option<bool>,
) -> visualci_core::diff::DiffOptions {
    visualci_core::diff::DiffOptions {
        threshold: threshold.unwrap_or(project.threshold),
        ignore_anti_aliasing: ignore_anti_aliasing.unwrap_or(project.ignore_anti_aliasing),
    }
}

/// The render cache key: engine, DPI and renderer version.
#[must_use]
pub fn renderer_key(engine: &str, dpi: i32, renderer_version: &str) -> String {
    format!("{engine}/{dpi}dpi/{renderer_version}")
}
