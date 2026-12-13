//! A `visualci.yml` written for a newer VisualCI (a key a newer CLI or the docs know, and this server doesn't yet)
//! still compares: the keys this server doesn't know are left out, and the build says so, rather than being refused.
//! Only top-level keys: a field this server doesn't know inside one it does still fails, naming it. The rule is
//! `visualci_core::config_keys`, which the CLI shares: it sends such a key as written.

pub use visualci_core::config_keys::known_only;

/// The warning for a file with keys this server doesn't know, naming them, or `None`.
#[must_use]
pub fn unknown_warning(value: Option<&serde_json::Value>) -> Option<String> {
    let unknown = visualci_core::config_keys::unknown(value?);
    let names = unknown.keys().map(|k| format!("`{k}`")).collect::<Vec<_>>().join(", ");
    (!unknown.is_empty())
        .then(|| format!("visualci.yml sets {names}, which this VisualCI server doesn't know yet, so it was left out."))
}

/// What the build's visualci.yml says about comparing, without where uploads come from, the gallery or the project:
/// whether a skipped build's file changed (`reruns`, sc-10932). `None` for no file (a stored `null` too).
#[must_use]
pub fn comparing_config(build: &crate::models::Build) -> Option<serde_json::Value> {
    let mut config = build.config.clone().filter(|c| !c.is_null())?;
    config.as_object_mut().map(|o| ["project", "group_depth", "uploads", "gallery"].map(|k| o.remove(k)));
    Some(config)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_key_this_server_doesnt_know_is_left_out_and_named() {
        let file = json!({ "threshold": 0.1, "zeta": 1, "alpha": { "x": 1 } });
        assert_eq!(super::known_only(&file), json!({ "threshold": 0.1 }));
        let warning = super::unknown_warning(Some(&file)).unwrap();
        assert!(warning.starts_with("visualci.yml sets `alpha`, `zeta`, which"), "{warning}");
        assert_eq!(super::unknown_warning(Some(&json!({ "threshold": 0.1 }))), None);
        assert!(crate::domain::build_settings::parse_config(&file).is_ok());
    }
}
