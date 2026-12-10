//! `visualci init`'s detectors for test tools that keep references in the repository: from their config files and
//! dependencies, and from the references they wrote. Each proposes one mapping per place the tool keeps them.

use std::collections::BTreeSet;

use visualci_core::local::{Mapping, pattern::Pattern};

use super::Proposal;
use super::scan::{PRUNE, Repo, common_dir, dir_of, join};
use crate::offline::verify::find::walk_pruned;

/// Every tool's proposals, in the order they claim files.
pub fn detect(repo: &Repo) -> Vec<Proposal> {
    [playwright, jest_image_snapshot, cypress_image_snapshot, laravel_rust, spatie, capybara, approvals]
        .iter()
        .flat_map(|detector| detector(repo))
        .collect()
}

/// References the tool rewrites in place when run with its update flag, compared with git.
pub fn in_git(references: String) -> Mapping {
    Mapping { references: Some(references), against: Some("git".into()), ..Mapping::default() }
}

/// A string value a JavaScript or TypeScript config sets for `key` (`testDir: './tests'`), if it's a literal.
fn js_string(text: &str, key: &str) -> Option<String> {
    let mut from = 0;
    while let Some(at) = text[from..].find(key).map(|i| i + from) {
        from = at + key.len();
        let before = text[..at].chars().next_back();
        let line = text[..at].rsplit('\n').next().unwrap_or_default().trim_start();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') || line.starts_with("//") {
            continue;
        }
        let rest = text[from..].trim_start().strip_prefix(':').map(str::trim_start);
        let Some(quote) = rest.and_then(|r| r.chars().next()).filter(|q| ['\'', '"', '`'].contains(q)) else {
            continue;
        };
        let value = &rest?[1..];
        return value.find(quote).map(|end| value[..end].to_string());
    }
    None
}

/// Whether git ignores `path` (relative to `base`), whether or not it exists. `check-ignore` refuses verify's
/// `--literal-pathspecs`, so it runs on its own here.
fn ignored(base: &std::path::Path, path: &str) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(base)
        .args(["check-ignore", "-q", "--no-index", "--", path])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The tracked files whose name ends with `suffix`.
fn tracked_ending<'a>(repo: &'a Repo, suffix: &'a str) -> impl Iterator<Item = &'a str> {
    repo.files.iter().filter(move |(p, t)| *t && p.ends_with(suffix)).map(|(p, _)| p.as_str())
}

/// The folders before the first folder `is_it` picks out in each path (`tests/a` for `tests/a/__snapshots__/x.png`).
fn before<'a>(paths: impl Iterator<Item = &'a str>, is_it: impl Fn(&str) -> bool) -> Vec<String> {
    paths
        .filter_map(|p| {
            let parts: Vec<&str> = p.split('/').collect();
            let at = parts[..parts.len() - 1].iter().position(|part| is_it(part))?;
            Some(parts[..at].join("/"))
        })
        .collect()
}

/// Playwright's `toHaveScreenshot`: references beside each spec in `<spec>-snapshots` folders, or where its
/// `pathTemplate` or the config's `snapshotPathTemplate` puts them, updated in place with `--update-snapshots=changed`.
fn playwright(repo: &Repo) -> Vec<Proposal> {
    repo.tool_files("playwright.config.")
        .into_iter()
        .filter_map(|(path, text)| {
            let dir = dir_of(&path);
            let test_dir = js_string(&text, "testDir").unwrap_or_default();
            let snapshot_dir = js_string(&text, "snapshotDir").unwrap_or_else(|| test_dir.clone());
            // `expect: { toHaveScreenshot: { pathTemplate } }` comes before the config's own template.
            let template = js_string(&text, "pathTemplate").or_else(|| js_string(&text, "snapshotPathTemplate"));
            let references = match template {
                Some(template) => {
                    let template = template.replace("{testDir}", &test_dir).replace("{snapshotDir}", &snapshot_dir);
                    let fixed = dir_of(template.split('{').next().unwrap_or_default());
                    join(&[&dir, &fixed, "**/*.png"])
                }
                None => join(&[&dir, &snapshot_dir, "**/*-snapshots/**/*.png"]),
            };
            let found =
                Pattern::parse(&references).is_ok_and(|p| repo.files.iter().any(|(f, _)| p.matches(f).is_some()));
            // Tests that only save `page.screenshot({ path })` keep no references: the folders detectors find them.
            (found || compares_screenshots(repo, &join(&[&dir, &test_dir]))).then(|| {
                Proposal::new("Playwright", in_git(references)).run("npx playwright test --update-snapshots=changed")
            })
        })
        .collect()
}

/// Whether a test under `root` compares screenshots with Playwright's references: `toHaveScreenshot`, or
/// `toMatchSnapshot` in a file that imports `@playwright/test`. Jest's and Vitest's `toMatchSnapshot` saves text
/// snapshots, so a repository that keeps those tests under Playwright's testDir isn't evidence (sc-12252).
fn compares_screenshots(repo: &Repo, root: &str) -> bool {
    const SOURCES: &[&str] = &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];
    let Ok(paths) = walk_pruned(&repo.base, root, &[], PRUNE) else { return false };
    paths.iter().filter(|p| p.rsplit_once('.').is_some_and(|(_, ext)| SOURCES.contains(&ext))).any(|p| {
        std::fs::read_to_string(repo.base.join(p)).is_ok_and(|text| {
            text.contains("toHaveScreenshot") || (text.contains("toMatchSnapshot") && text.contains("@playwright/test"))
        })
    })
}

/// jest-image-snapshot, on its own or under Storybook's test runner: `<name>-snap.png` in `__image_snapshots__` beside
/// each test, or in its `customSnapshotsDir`, updated in place with `-u`.
fn jest_image_snapshot(repo: &Repo) -> Vec<Proposal> {
    let storybook = repo.depends_on("package.json", "\"@storybook/test-runner\"");
    let mut packages = repo.depends_on("package.json", "\"jest-image-snapshot\"");
    packages.extend(storybook.iter().cloned());
    let found: Vec<String> = tracked_ending(repo, "-snap.png").map(dir_of).collect();
    let references = if !found.is_empty() {
        join(&[&common_dir(found.iter().map(String::as_str)), "**/*-snap.png"])
    } else if !packages.is_empty() {
        join(&[&common_dir(packages.iter().map(String::as_str)), "**/__image_snapshots__/*-snap.png"])
    } else {
        return Vec::new();
    };
    let vitest = !repo.depends_on("package.json", "\"vitest\"").is_empty();
    let (tool, run) = if !storybook.is_empty() {
        ("Storybook test runner (jest-image-snapshot)", "npx test-storybook -u")
    } else if vitest && repo.depends_on("package.json", "\"jest\"").is_empty() {
        ("jest-image-snapshot", "npx vitest run -u")
    } else {
        ("jest-image-snapshot", "npx jest -u")
    };
    let note = "To leave the references alone instead, set jest-image-snapshot's storeReceivedOnFailure: true and map \
                each __received_output__/{name}-received.png to {dir}/../{name}-snap.png";
    vec![Proposal::new(tool, in_git(references)).run(run).note(note.into())]
}

/// cypress-image-snapshot (and @simonsmith's fork): `cypress/snapshots/<spec>/<name>.snap.png`, updated in place with
/// `--env updateSnapshots=true`. One proposal per snapshots folder.
fn cypress_image_snapshot(repo: &Repo) -> Vec<Proposal> {
    let mut roots: BTreeSet<String> = repo
        .depends_on("package.json", "cypress-image-snapshot\"")
        .iter()
        .map(|dir| join(&[dir, "cypress/snapshots"]))
        .collect();
    let found = before(tracked_ending(repo, ".snap.png"), |p| p == "snapshots");
    roots.extend(found.iter().map(|dir| join(&[dir, "snapshots"])));
    roots
        .iter()
        .map(|root| {
            // The plugin takes each shot with cy.screenshot, which leaves a copy in Cypress's screenshots folder.
            let screenshots = join(&[dir_of(root).as_str(), "screenshots/**"]);
            let mut proposal = Proposal::new("cypress-image-snapshot", in_git(join(&[root, "**/*.snap.png"])))
                .run("npx cypress run --env updateSnapshots=true");
            proposal.output = vec![screenshots];
            proposal
        })
        .collect()
}

/// Laravel Rust's snapshot-testing-laravel: `tests/__screenshots__/<name>.<platform>.png`, updated in place with
/// `UPDATE_SNAPSHOTS=1`.
fn laravel_rust(repo: &Repo) -> Vec<Proposal> {
    repo.depends_on("Cargo.toml", "snapshot-testing-laravel")
        .into_iter()
        .filter(|dir| repo.base.join(dir).join("tests").is_dir())
        .map(|dir| {
            Proposal::new("snapshot-testing-laravel", in_git(join(&[&dir, "tests/__screenshots__/**/*.png"])))
                .run("UPDATE_SNAPSHOTS=1 cargo test")
        })
        .collect()
}

/// Spatie's snapshot assertions for Laravel and PHP (PHPUnit or Pest): image snapshots in `__snapshots__` folders,
/// updated in place with `--update-snapshots`. Only when there are images: most of its snapshots are text.
fn spatie(repo: &Repo) -> Vec<Proposal> {
    let pest = repo.depends_on("composer.json", "spatie/pest-plugin-snapshots");
    let mut dirs = repo.depends_on("composer.json", "spatie/phpunit-snapshot-assertions");
    dirs.extend(pest.iter().cloned());
    // Its files are named after the test and method: `InvoiceTest__test_it_draws__1.png`.
    let named = |p: &str| p.rsplit('/').next().is_some_and(|f| f.matches("__").count() >= 2);
    let found =
        before(repo.files.iter().filter(|(p, t)| *t && named(p)).map(|(p, _)| p.as_str()), |p| p == "__snapshots__");
    let found: Vec<&String> = found.iter().filter(|f| dirs.iter().any(|d| f.starts_with(d.as_str()))).collect();
    if found.is_empty() {
        return Vec::new();
    }
    let root = common_dir(found.iter().map(|f| f.as_str()));
    let run =
        if pest.is_empty() { "vendor/bin/phpunit -d --update-snapshots" } else { "vendor/bin/pest --update-snapshots" };
    vec![Proposal::new("Spatie snapshot assertions", in_git(join(&[&root, "**/__snapshots__/**/*.png"]))).run(run)]
}

/// capybara-screenshot-diff: `doc/screenshots`, where each run writes a changed screenshot over the committed one.
/// Its own files beside them (`.base.png`, `.diff.png`, `.attempt_1.png`) must be ignored by git, or verify reads them
/// as new snapshots: init says so when they aren't.
fn capybara(repo: &Repo) -> Vec<Proposal> {
    repo.depends_on("Gemfile", "capybara-screenshot-diff")
        .into_iter()
        .map(|dir| {
            let root = join(&[&dir, "doc/screenshots"]);
            let unignored: Vec<&str> = ["*.base.png", "*.diff.png", "*.attempt_*.png"]
                .into_iter()
                .filter(|glob| {
                    let sample = join(&[&root, &glob.replace('*', "x")]);
                    !ignored(&repo.base, &sample)
                })
                .collect();
            let note = if unignored.is_empty() {
                "Run your tests as they are: each changed screenshot is written over its reference".to_string()
            } else {
                format!(
                    "Add {} to .gitignore: verify reads every file in {root}/ that git doesn't ignore",
                    unignored.join(", ")
                )
            };
            Proposal::new("capybara-screenshot-diff", in_git(join(&[&root, "**/*.png"]))).note(note)
        })
        .collect()
}

/// Verify (.NET) and ApprovalTests: `<name>.received.<ext>` written beside `<name>.verified.<ext>` (or `.approved.`)
/// when it differs.
fn approvals(repo: &Repo) -> Vec<Proposal> {
    [("verified", "Verify"), ("approved", "ApprovalTests")]
        .into_iter()
        .filter_map(|(word, tool)| {
            let marker = format!(".{word}.");
            let dirs: Vec<String> = repo
                .files
                .iter()
                .filter(|(p, t)| *t && p.rsplit('/').next().is_some_and(|f| f.contains(&marker)))
                .map(|(p, _)| dir_of(p))
                .collect();
            if dirs.is_empty() {
                return None;
            }
            let root = common_dir(dirs.iter().map(String::as_str));
            let mapping = Mapping {
                new: Some(join(&[&root, "**/{name}.received.{ext}"])),
                reference: Some(format!("{{dir}}/{{name}}.{word}.{{ext}}")),
                ..Mapping::default()
            };
            Some(
                Proposal::new(tool, mapping).note(
                    "Run your tests: each file that differs is written beside its reference as <name>.received.<ext>"
                        .into(),
                ),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::js_string;

    #[test]
    fn reads_literal_strings_from_a_config() {
        let text = "export default defineConfig({\n  testDir: './e2e',\n  snapshotPathTemplate: \
                    \"{testDir}/__screenshots__/{testFilePath}/{arg}{ext}\",\n  outputDir: `out`,\n})";
        assert_eq!(js_string(text, "testDir").as_deref(), Some("./e2e"));
        assert_eq!(
            js_string(text, "snapshotPathTemplate").as_deref(),
            Some("{testDir}/__screenshots__/{testFilePath}/{arg}{ext}")
        );
        assert_eq!(js_string(text, "outputDir").as_deref(), Some("out"));
        assert_eq!(js_string("const testDir = dir; x.testDir: 'no'", "testDir"), None);
        assert_eq!(js_string("{ snapshotDir: path.join(a, b) }", "snapshotDir"), None);
        assert_eq!(js_string("  // testDir: './old',\n  testDir: 'e2e',", "testDir").as_deref(), Some("e2e"));
        assert_eq!(js_string("snapshotPathTemplate: 'a/{arg}{ext}'", "pathTemplate"), None);
    }
}
