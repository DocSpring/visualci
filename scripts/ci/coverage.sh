#!/usr/bin/env bash
# The tests, measured: runs a test suite under cargo-llvm-cov and fails when the share of lines it runs falls below
# that suite's floor. CI's test job runs the crates' (the CLI and its libraries), its app job app/'s; each prints the
# coverage of every file in the job's log.
#
#   scripts/ci/coverage.sh crates|app [cargo test args...]
#   COVERAGE_SHARD=k/n scripts/ci/coverage.sh app    every n-th of app/'s tests, from the k-th, with no report
#   scripts/ci/coverage.sh report app                 the report of every profile in target/llvm-cov-target
#
# CI's app job runs in two parts on two runners (sc-11988: app/'s tests took 9 minutes on one, on the CI's critical
# path): each runs half the tests with COVERAGE_SHARD, the second sends its profiles (target/llvm-cov-target/*.profraw)
# to the first, and the first reports on both. A profile names each function by its name and a hash of its code, not by
# the binary's bytes, so the second runner's build of the same commit counts in the first's report.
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
report_only=
if [ "$suite" = report ]; then
  report_only=1 suite=${1:?which report: app}
  shift
fi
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
# app/'s test threads get 1.75 MiB of stack here, a quarter MiB less than `cargo test` gives them, so a test that grows
# toward the 2 MiB limit fails CI with room to spare and names itself ("thread '<test>' has overflowed its stack").
# Three times a test crept up to the limit and aborted the whole binary on a dependency bump (#558, #662, #961). The fix
# is to build the step that grew in a frame of its own (`domain::boxed`). The stack is set through the runner, so it
# reaches only the test binaries: RUST_MIN_STACK in the environment also shrinks rustc's own stack.
if [ "$suite" = app ]; then
  host=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
  export "CARGO_TARGET_${host}_RUNNER=env RUST_MIN_STACK=1835008"
fi
# app/'s own test binaries (app/Cargo.toml's [[test]] other than `app`, tests/all.rs) each run in a process of their own,
# most of them a memory test whose allocator counts the whole process, and nearly all on one thread. cargo runs test
# binaries one after another, which left 3 of the runner's 4 CPUs idle for their 3.6 minutes after tests/all.rs (9 Dec
# 2026, sc-11988): they run beside it instead, and one report covers every run. With test arguments (one test, a
# filter) everything runs in one cargo run, as before.
if [ -n "$report_only" ]; then
  cargo llvm-cov report "${packages[@]}" --fail-under-lines "$floor"
  exit 0
fi
shard=${COVERAGE_SHARD:-1/1}
k=${shard%/*} n=${shard#*/}
if ! [[ $k =~ ^[0-9]+$ && $n =~ ^[0-9]+$ ]] || [ "$k" -lt 1 ] || [ "$k" -gt "$n" ] ||
  { [ "$n" -gt 1 ] && { [ "$suite" != app ] || [ $# -gt 0 ]; }; }; then
  echo "coverage.sh: COVERAGE_SHARD=$shard: k/n with 1 <= k <= n, for app's whole suite" >&2
  exit 2
fi
# Every n-th line, from the k-th
mine() { awk -v k="$k" -v n="$n" '(NR - 1) % n == k - 1'; }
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
  own=$(printf '%s\n' "$own" | sort | mine)
  pids=() names=()
  for test in $own; do
    "${cov[@]}" --test "$test" >"$logs/$test.log" 2>&1 &
    pids+=($!) names+=("$test")
  done
  failed=()
  if [ "$n" -eq 1 ]; then
    "${cov[@]}" --lib --bins --test app || failed+=(app)
  else
    if [ "$k" -eq 1 ]; then "${cov[@]}" --bins || failed+=(bins); fi
    # The library's and tests/all.rs's tests by name: every n-th, so each part gets as many of each module's. --exact,
    # so a name never also picks the tests it's the start of.
    for target in lib app; do
      if [ $target = lib ]; then sel=(--lib); else sel=(--test app); fi
      # A list that fails, or finds none, fails here: never a part that quietly runs nothing
      list=$("${cov[@]}" "${sel[@]}" -- --list --format terse | sed -n 's/: test$//p' | sort | mine)
      [ -n "$list" ] || { echo "coverage.sh: no $target tests for part $shard" >&2; exit 1; }
      mapfile -t tests <<<"$list"
      "${cov[@]}" "${sel[@]}" -- --exact "${tests[@]}" || failed+=("$target")
    done
  fi
  for i in "${!pids[@]}"; do
    wait "${pids[$i]}" || failed+=("${names[$i]}")
    cat "$logs/${names[$i]}.log"
  done
  if [ ${#failed[@]} -gt 0 ]; then
    echo "coverage.sh: failed: ${failed[*]}" >&2
    exit 1
  fi
  [ "$n" -gt 1 ] || cargo llvm-cov report "${packages[@]}" --fail-under-lines "$floor"
  exit 0
fi
cargo llvm-cov --locked "${packages[@]}" --fail-under-lines "$floor" "$@"
if [ "$suite" = crates ]; then
  cargo test --locked --doc "${packages[@]}"
fi
