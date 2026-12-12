#!/usr/bin/env bash
# The tests, measured: runs a test suite under cargo-llvm-cov and fails when the share of lines it runs falls below
# that suite's floor. CI's test job runs the crates' (the CLI and its libraries), its app job app/'s; each prints the
# coverage of every file in the job's log.
#
#   scripts/ci/coverage.sh crates|app [cargo test args...]
#
# app/'s need Postgres and a blob store, as for `cargo test -p visualci-app` (AGENTS.md). cargo-llvm-cov comes from
# mise.toml, llvm-tools from rust-toolchain.toml. llvm-cov doesn't run doctests on stable Rust, so the crates' run
# them uninstrumented afterwards (app/ has none: give it the same step if it gets one).
#
# A floor only goes up: when a change raises a suite's coverage a point or more past its floor, raise the floor with it.
# Never lower one to let a change through: test the code it adds. Measured 6 Dec 2026 (sc-9611): crates 78.2%, app
# 88.7% of lines.
set -euo pipefail

suite=${1:?which tests: crates or app}
shift
case $suite in
  crates) floor=77 packages=(--workspace --exclude visualci-app) ;;
  app) floor=87 packages=(-p visualci-app) ;;
  *)
    echo "coverage.sh: no suite '$suite' (crates or app)" >&2
    exit 2
    ;;
esac

# CI's jobs install cargo-llvm-cov with mise-action. On a build machine (`mise run ci:test`), mise installs it on first
# use, and its directory goes on PATH here: the shell's PATH was set before it was installed.
if ! cargo llvm-cov --version >/dev/null 2>&1; then
  mise install -q aqua:taiki-e/cargo-llvm-cov
  PATH=$(mise where aqua:taiki-e/cargo-llvm-cov):$PATH
fi
# A toolchain installed before rust-toolchain.toml listed llvm-tools gets it without a question (cargo-llvm-cov asks
# outside CI, and on-dev's output hides a prompt with no newline).
export CARGO_LLVM_COV_SETUP=yes
# app/'s own test binaries (app/Cargo.toml's [[test]] other than `app`, tests/all.rs) each run in a process of their own,
# most of them a memory test whose allocator counts the whole process, and nearly all on one thread. cargo runs test
# binaries one after another, which left 3 of the runner's 4 CPUs idle for their 3.6 minutes after tests/all.rs (9 Dec
# 2026, sc-11988): they run beside it instead, and one report covers every run. With test arguments (one test, a
# filter) everything runs in one cargo run, as before.
if [ "$suite" = app ] && [ $# -eq 0 ]; then
  cov=(cargo llvm-cov --no-report --locked "${packages[@]}")
  cargo llvm-cov clean --workspace
  # Every test target built in one cargo run: listing their tests runs none
  "${cov[@]}" --tests -- --list >/dev/null
  logs=$(mktemp -d)
  trap 'rm -rf "$logs"' EXIT
  # Cargo's own list of app/'s test targets, so no entry is left out however it's written
  own=$(cargo metadata --no-deps --locked --format-version 1 |
    jq -r '.packages[] | select(.name == "visualci-app") | .targets[] | select(.kind == ["test"] and .name != "app") | .name')
  [ -n "$own" ] || { echo "coverage.sh: found none of app/'s test targets besides app" >&2; exit 1; }
  pids=() names=()
  for test in $own; do
    "${cov[@]}" --test "$test" >"$logs/$test.log" 2>&1 &
    pids+=($!) names+=("$test")
  done
  # The library's unit tests too: 50 s before tests/all.rs started (12 Dec 2026, sc-11988)
  "${cov[@]}" --lib >"$logs/lib.log" 2>&1 &
  pids+=($!) names+=(lib)
  failed=()
  "${cov[@]}" --bins --test app || failed+=(app)
  for i in "${!pids[@]}"; do
    wait "${pids[$i]}" || failed+=("${names[$i]}")
    cat "$logs/${names[$i]}.log"
  done
  if [ ${#failed[@]} -gt 0 ]; then
    echo "coverage.sh: failed: ${failed[*]}" >&2
    exit 1
  fi
  cargo llvm-cov report "${packages[@]}" --fail-under-lines "$floor"
  exit 0
fi
cargo llvm-cov --locked "${packages[@]}" --fail-under-lines "$floor" "$@"
if [ "$suite" = crates ]; then
  cargo test --locked --doc "${packages[@]}"
fi
