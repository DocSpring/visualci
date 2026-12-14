#!/bin/sh
# cigen's black-box conformance harness (`cigen-store-conformance`, crates/passstore-conformance), built from
# DocSpring/cigen at a pinned commit, for app/tests/cigen_conformance.rs: every protocol case cigen's reference store
# passes, run against VisualCI's store at /cigen/v1 (sc-12886). Prints the binary's path, and in GitHub Actions sets
# CIGEN_CONFORMANCE_BIN for later steps.
#
# The harness isn't released, so it's built here. The commit pins its source: git fetches it by hash. Cargo runs from
# this repository's root, so the build uses rust-toolchain.toml here, not cigen's. Move the pin when cigen changes the
# protocol or adds cases.
set -eu

commit=4acf20342ca2a764a97e8b66d7ba8d5a8a40d86b

dir="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/cigen-conformance-$commit"
bin="$dir/target/release/cigen-store-conformance"
if [ ! -x "$bin" ]; then
  mkdir -p "$dir/src"
  git -C "$dir/src" init -q
  git -C "$dir/src" fetch -q --depth 1 https://github.com/DocSpring/cigen.git "$commit"
  git -C "$dir/src" -c advice.detachedHead=false checkout -q FETCH_HEAD
  [ "$(git -C "$dir/src" rev-parse HEAD)" = "$commit" ] || { echo "fetched the wrong commit of cigen" >&2; exit 1; }
  cargo build --release --locked --quiet --manifest-path "$dir/src/Cargo.toml" --target-dir "$dir/target" \
    -p cigen-passstore-conformance >&2
fi
"$bin" --help | head -n 1 >&2
if [ -n "${GITHUB_ENV:-}" ]; then
  echo "CIGEN_CONFORMANCE_BIN=$bin" >> "$GITHUB_ENV"
fi
echo "$bin"
