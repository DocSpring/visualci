#!/usr/bin/env bash
# CI's lint job, and `mise run ci:lint`: clippy over the root workspace, snapshot-diff without its default features (it
# goes on crates.io and builds without schemars too), and unused dependencies in each of the three Rust workspaces
# (cargo-shear; ignores in each Cargo.toml's [package.metadata.cargo-shear], with the reason beside them). Formatting is
# the pre-commit hook's (lefthook.yml). It builds Rust: run it on a build machine, not a laptop or a small agent VM.
set -uo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 1
# shellcheck source=scripts/ci/checks.sh
. scripts/ci/checks.sh

check clippy cargo clippy --locked --workspace --all-targets -- -D warnings
check clippy-snapshot-diff cargo clippy --locked -p snapshot-diff --no-default-features --all-targets -- -D warnings
check cargo-shear cargo shear
check cargo-shear-gallery bash -c 'cd clients/gallery/rust && cargo shear'
check cargo-shear-loco bash -c 'cd clients/gallery/rust/examples/loco && cargo shear'
checks_done
