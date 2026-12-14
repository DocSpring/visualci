#!/bin/sh
# cigen's released binary (Linux x86_64), pinned by version and checksum, for app/tests/cigen_client.rs: the app's
# test runs cigen's own client (`cigen plan --store-url`, `cigen record`) against cigen's pass-record store at
# /cigen/v1 (sc-9205). Prints the binary's path, and in GitHub Actions sets CIGEN_BIN for later steps.
#
# cigen's conformance harness (scripts/ci/cigen_conformance.sh) checks the protocol's cases; this checks cigen's own
# client against the store. Move the pin with cigen's releases: the checksum is the release's own
# cigen-x86_64-unknown-linux-musl.tar.gz.sha256.
set -eu

version=v0.4.0
sha256=a221a2e3d4b814cd12ca1ee4f799f8f953f8b7f0cbbfc4b6bf2ab1b9aa8b1502

dir="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/cigen-$version"
mkdir -p "$dir"
if [ ! -x "$dir/bin/cigen" ]; then
  curl -fsSL --retry 3 -o "$dir/cigen.tar.gz" \
    "https://github.com/DocSpring/cigen/releases/download/$version/cigen-x86_64-unknown-linux-musl.tar.gz"
  echo "$sha256  $dir/cigen.tar.gz" | sha256sum -c - >&2
  mkdir -p "$dir/unpacked" "$dir/bin"
  tar xzf "$dir/cigen.tar.gz" -C "$dir/unpacked"
  found=$(find "$dir/unpacked" -type f -name cigen | head -n 1)
  [ -n "$found" ] || { echo "no cigen binary in the release's archive" >&2; exit 1; }
  install -m 0755 "$found" "$dir/bin/cigen"
fi
"$dir/bin/cigen" --version >&2
if [ -n "${GITHUB_ENV:-}" ]; then
  echo "CIGEN_BIN=$dir/bin/cigen" >> "$GITHUB_ENV"
fi
echo "$dir/bin/cigen"
