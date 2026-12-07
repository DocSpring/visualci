//! Build ids from `--build` or `VISUALCI_BUILD_ID`, checked before any request.

use anyhow::{Context, Result, bail};

/// A build id as `build create` prints it, refused before any request when it's empty or malformed: a CI script that
/// ran on after a failed `build create` passes an empty one, which would otherwise ask for `/api/v1/builds//finalize`
/// and bury the real failure under a confusing 405 (sc-9034).
pub fn checked(id: Option<String>) -> Result<String> {
    let id = id.context("pass --build or set VISUALCI_BUILD_ID")?;
    let id = id.trim();
    if id.is_empty() {
        bail!("the build id is empty (--build or VISUALCI_BUILD_ID): did `visualci build create` fail earlier?");
    }
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("{id:?} isn't a build id (--build or VISUALCI_BUILD_ID): use the id `visualci build create` printed");
    }
    Ok(id.to_string())
}

#[cfg(test)]
mod tests {
    use super::checked;

    #[test]
    fn an_empty_or_malformed_build_id_is_refused_before_any_request() {
        for empty in ["", "  ", "\n"] {
            let error = format!("{:#}", checked(Some(empty.to_string())).unwrap_err());
            assert!(error.contains("the build id is empty") && error.contains("build create"), "{empty:?}: {error}");
        }
        for bad in ["01a2/../x", "b1?x=1", "<html>", "a b"] {
            let error = format!("{:#}", checked(Some(bad.to_string())).unwrap_err());
            assert!(error.contains("isn't a build id"), "{bad:?}: {error}");
        }
        assert!(format!("{:#}", checked(None).unwrap_err()).contains("VISUALCI_BUILD_ID"));
        assert_eq!(
            checked(Some("01a250c2-911e-04b9-cf3c-f4de5e55ed81\n".into())).unwrap(),
            "01a250c2-911e-04b9-cf3c-f4de5e55ed81"
        );
        assert_eq!(checked(Some("b1".into())).unwrap(), "b1");
        // `build download` takes a build's number, with or without its `#` (stripped before this check)
        assert_eq!(checked(Some("12".into())).unwrap(), "12");
    }
}
