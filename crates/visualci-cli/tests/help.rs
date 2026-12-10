//! `visualci --help` fits one 80x24 screen (DESIGN.md's limits): it lists the everyday commands, and `visualci help
//! all` every one.

use std::process::Command;

fn help(args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_visualci")).args(args).output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn help_fits_one_screen_and_help_all_lists_every_command() {
    let short = help(&["--help"]);
    // Room for the three commands hidden until Local VisualCI's launch (init, review, report).
    assert!(short.lines().count() + 3 <= 24, "{short}");
    assert!(short.contains("Run `visualci help all` for every command."), "{short}");
    assert!(short.contains("  verify ") && !short.contains("  diff "), "{short}");
    let all = help(&["help", "all"]);
    for command in ["fingerprint", "diff", "render", "build", "config", "publish", "release", "verify", "upload"] {
        assert!(all.contains(&format!("  {command} ")), "{command}: {all}");
    }
    for text in [&short, &all] {
        assert!(text.lines().all(|l| l.chars().count() <= 80), "a line past 80 columns:\n{text}");
    }
    // A command left out of --help still runs and has its own help.
    assert!(help(&["diff", "--help"]).contains("Compare two images on this machine."));
}

#[test]
fn fetch_names_the_results_folder_it_writes() {
    let fetch = help(&["fetch", "--help"]);
    assert!(fetch.contains("into the results folder (`.visualci`, or visualci.yml's `local.results`)"), "{fetch}");
    assert!(!fetch.contains("visualci/results"), "{fetch}");
}

#[test]
fn report_shares_reviews_fetched_run_flags_in_words_that_fit_it() {
    for command in ["review", "report"] {
        let text = help(&[command, "--help"]);
        assert!(
            text.contains("Use a fetched CI run in a checkout that isn't at the run's commit"),
            "{command}: {text}"
        );
        assert!(!text.contains("approved over"), "{command}: {text}");
    }
}
