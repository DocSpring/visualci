//! A build whose CI runner's OS image changed since its baseline's says so: a new Ubuntu (GitHub's `ubuntu-latest`
//! moving to the next release) brings new fonts, and every screenshot changes with them. The CLI records the runner's
//! image (`environment_info.image_os`, GitHub Actions' `ImageOS`, such as `ubuntu24`); a build with changes whose image
//! differs from its anchor's gets one warning, in its check, its page and get_build alike. Only when both builds name
//! an image: an older CLI, another CI provider or a self-hosted runner names none.

use crate::models::{Build, Snapshot};

/// The runner image a build names, if any.
fn image(build: &Build) -> Option<&str> {
    build.environment_info.get("image_os").and_then(serde_json::Value::as_str).filter(|s| !s.is_empty())
}

/// The warning for `build`, compared with `anchor`, when it has changes and its runner image differs from the anchor's.
#[must_use]
pub fn warning(build: &Build, anchor: Option<&Build>, rows: &[Snapshot]) -> Option<String> {
    let anchor = anchor?;
    let (now, then) = (image(build)?, image(anchor)?);
    if now == then || !rows.iter().any(super::snapshots::is_change) {
        return None;
    }
    Some(format!(
        "The CI runner's OS changed since the baseline: build #{} ran on {then}, this one on {now}. A new OS brings new \
         fonts, so expect changes everywhere text is drawn: pin the job to a fixed release (runs-on: ubuntu-24.04, not \
         ubuntu-latest), or review these as the OS's.",
        anchor.number
    ))
}
