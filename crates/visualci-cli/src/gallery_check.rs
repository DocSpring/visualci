//! `visualci config check --names <file>`: the screenshots a suite will send, checked against visualci.yml's gallery
//! before any build. A screenshot a gallery group publishes needs a title in `gallery.entries`; under `gallery.strict`
//! the server fails the build without one (`gallery_untitled`), which a suite otherwise learns only after a whole CI
//! run (VisualCI's own builds 5189 and 5209, 10 Dec 2026). The rule is the server's: `Gallery::untitled`.

use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};
use visualci_core::config::{Config, Gallery};
use visualci_core::gallery_entries::{untitled_error, untitled_warning};

/// What the names come to: `Err` with the error the server would fail the build with, `Ok` with a note or warning to
/// print (or nothing).
pub(crate) fn verdict(gallery: Option<&Gallery>, names: &[&str]) -> Result<Option<String>, String> {
    let Some(gallery) = gallery else {
        return Ok(Some("visualci.yml has no gallery: no screenshot needs a title".into()));
    };
    let mut untitled = gallery.untitled(names.iter().copied());
    untitled.sort_unstable();
    untitled.dedup();
    if untitled.is_empty() {
        return Ok(None);
    }
    if gallery.strict { Err(untitled_error(&untitled)) } else { Ok(untitled_warning(&untitled)) }
}

/// Read the names (one a line; `-` reads them from stdin) and print what [`verdict`] says. Returns whether the build
/// would pass.
///
/// # Errors
/// When the names can't be read.
pub(crate) fn check(config: &Config, names: &Path) -> Result<bool> {
    let mut text = String::new();
    if names == Path::new("-") {
        std::io::stdin().read_to_string(&mut text).context("reading snapshot names from stdin")?;
    } else {
        text = std::fs::read_to_string(names).with_context(|| format!("reading {}", names.display()))?;
    }
    let list: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    match verdict(config.gallery.as_ref(), &list) {
        Ok(note) => {
            if let Some(note) = note {
                eprintln!("{note}");
            }
            eprintln!("{} snapshot names checked against the gallery", list.len());
            Ok(true)
        }
        Err(error) => {
            eprintln!("visualci: {error}");
            let untitled = config.gallery.as_ref().map(|g| g.untitled(list.iter().copied())).unwrap_or_default();
            eprintln!("Add these to visualci.yml's gallery.entries, each with a title:");
            for glob in folder_globs(&untitled) {
                eprintln!("  \"{glob}\":\n    title: ...");
            }
            Ok(false)
        }
    }
}

/// One glob per state folder of the names (`screenshots/app/quotas/both/*`), sorted, each once.
fn folder_globs(names: &[&str]) -> Vec<String> {
    let mut globs: Vec<String> = names
        .iter()
        .map(|n| n.rsplit_once('/').map_or_else(|| (*n).to_string(), |(dir, _)| format!("{dir}/*")))
        .collect();
    globs.sort_unstable();
    globs.dedup();
    globs
}

#[cfg(test)]
mod tests {
    use super::{folder_globs, verdict};
    use visualci_core::config::Config;

    fn config(strict: bool) -> Config {
        let yml = format!(
            "gallery:\n  strict: {strict}\n  groups:\n    - name: App\n      include: [\"screenshots/app/**/1440-light\"]\n  \
             entries:\n    \"screenshots/app/org/*\":\n      title: Organization\n"
        );
        crate::config_file::parse(&yml).expect("a config")
    }

    #[test]
    fn a_published_screenshot_with_no_title_fails_under_strict() {
        let c = config(true);
        let names = [
            "screenshots/app/org/1440-light",
            "screenshots/app/quotas/both/1440-light",
            "screenshots/app/quotas/both/1440-light",
            "screenshots/app/quotas/both/390-light",
            "screenshots/landing/1440-light",
        ];
        let error = verdict(c.gallery.as_ref(), &names).expect_err("fails");
        // Only what a group publishes, once each: 390 and the landing page aren't in the group
        assert!(error.contains("1 screenshot the gallery publishes has no title"), "{error}");
        assert!(error.contains("screenshots/app/quotas/both/1440-light"), "{error}");
        assert!(!error.contains("390-light") && !error.contains("landing"), "{error}");
    }

    #[test]
    fn the_missing_entries_are_named_by_state_folder() {
        let names = ["screenshots/app/quotas/both/1440-light", "screenshots/app/quotas/both/390-dark", "loose"];
        assert_eq!(folder_globs(&names), ["loose", "screenshots/app/quotas/both/*"]);
    }

    #[test]
    fn titled_screenshots_pass_and_without_strict_only_warn() {
        let c = config(true);
        assert_eq!(verdict(c.gallery.as_ref(), &["screenshots/app/org/1440-light"]), Ok(None));
        let c = config(false);
        let warning = verdict(c.gallery.as_ref(), &["screenshots/app/new/1440-light"]).expect("passes");
        assert!(warning.is_some_and(|w| w.contains("screenshots/app/new/1440-light")));
        let none: Config = crate::config_file::parse("{}").expect("a config");
        assert!(verdict(none.gallery.as_ref(), &["screenshots/app/new/1440-light"]).is_ok());
    }
}
