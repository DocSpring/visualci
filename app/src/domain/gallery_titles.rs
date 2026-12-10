//! visualci.yml's `gallery.entries` on a build: the screenshots it sends that the gallery publishes with no title. The
//! build's warnings list them, or with `gallery.strict` the build fails with them (`processing`).

use visualci_core::gallery_entries::{untitled_error, untitled_warning};

use crate::models::{Build, Project, Snapshot};

/// The error code of a build that failed under `gallery.strict`.
pub const GALLERY_UNTITLED: &str = "gallery_untitled";

/// The build's image snapshots in the gallery's environment that a group publishes with no title (each name once, in
/// order), and whether `gallery.strict` is on. `None` without a gallery, with the project's gallery off (it publishes
/// nothing, and `build_settings` says so), or with a file that no longer validates (which it also says).
fn untitled(project: &Project, build: &Build, snapshots: &[Snapshot]) -> Option<(Vec<String>, bool)> {
    if !project.gallery_enabled {
        return None;
    }
    let gallery = super::build_settings::stored_config(build).ok().flatten()?.gallery?;
    let environment = gallery.environment();
    let images = snapshots.iter().filter(|s| s.kind == "image" && s.environment == environment);
    let mut names: Vec<String> =
        gallery.untitled(images.map(|s| s.name.as_str())).into_iter().map(str::to_string).collect();
    names.sort();
    names.dedup();
    Some((names, gallery.strict))
}

/// The warning that lists them, without `gallery.strict`.
#[must_use]
pub fn warning(project: &Project, build: &Build, snapshots: &[Snapshot]) -> Option<String> {
    let (names, strict) = untitled(project, build, snapshots)?;
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    if strict { None } else { untitled_warning(&names) }
}

/// The error the build fails with, under `gallery.strict`, when there are any.
#[must_use]
pub fn error(project: &Project, build: &Build, snapshots: &[Snapshot]) -> Option<String> {
    let (names, strict) = untitled(project, build, snapshots)?;
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    (strict && !names.is_empty()).then(|| untitled_error(&names))
}
