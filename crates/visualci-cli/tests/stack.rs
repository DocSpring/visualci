//! The CLI runs in a small main-thread stack. Windows gives the main thread 1 MB, and a debug build's clap builder
//! for every subcommand lives in one stack frame, so a few more arguments written inline in `Command`'s variants once
//! overflowed it (#686's Windows job). Here the limit is 900 KB, under Windows' 1 MB, so the frame's growth fails on
//! Linux first. To make room, give a variant's arguments a `#[derive(Args)]` struct of their own (as `DiffArgs`,
//! `TestArgs` and the rest are): clap builds each such struct in its own call.
#![cfg(target_os = "linux")]

use std::process::Command;

const STACK_KB: u32 = 900;

fn run_in_small_stack(args: &str) -> std::process::Output {
    let script = format!("ulimit -s {STACK_KB} && exec \"$0\" {args}");
    Command::new("sh").arg("-c").arg(script).arg(env!("CARGO_BIN_EXE_visualci")).output().unwrap()
}

#[test]
fn the_cli_parses_and_runs_in_a_900_kb_stack() {
    for args in ["--version", "--help", "build --help", "build snapshot --help", "render --help", "diff --help"] {
        let out = run_in_small_stack(args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "`visualci {args}` in a {STACK_KB} KB stack: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // A command that runs, not only parses: diff of an image it can't read exits 2 with its reason, not a crash.
    let out = run_in_small_stack("diff /nonexistent/a.png /nonexistent/b.png");
    assert_eq!(out.status.code(), Some(2), "{}", String::from_utf8_lossy(&out.stderr));
}
