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
