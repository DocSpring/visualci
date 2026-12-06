#!/usr/bin/env bash
# Packages a built CLI as its release archive: visualci-<target>.tar.gz holding visualci, or on Windows
# visualci-<target>.zip holding visualci.exe, each with the licence, and a .sha256 file beside it. No version in the
# name, so https://github.com/DocSpring/visualci/releases/latest/download/visualci-<target>.tar.gz always names the
# latest one (install.sh downloads that, or the release $VISUALCI_VERSION names). release.yml runs it; CI's action-os
# job too, and installs the result with install.sh, so a Windows or macOS package is tried before a release.
#
#   scripts/ci/package_cli.sh <target> <directory holding the built visualci or visualci.exe> <out directory>
# Prints the archive's file name, relative to the out directory (Git Bash's own paths, /d/a/..., mean nothing to
# the Windows tools later steps run).
set -euo pipefail
target=$1 bin=$(cd "$2" && pwd) out=$3
root=$(cd "$(dirname "$0")/../.." && pwd)
name=visualci-$target
mkdir -p "$out" && out=$(cd "$out" && pwd) && cd "$out"
rm -rf "$name" && mkdir "$name" && cp "$root"/LICENSE* "$name/"
case $target in
  *-windows-*)
    cp "$bin/visualci.exe" "$name/"
    archive=$name.zip
    rm -f "$archive" && 7z a -tzip -bso0 "$archive" "$name" >/dev/null
    ;;
  *)
    cp "$bin/visualci" "$name/"
    archive=$name.tar.gz
    tar czf "$archive" "$name"
    ;;
esac
rm -rf "$name"
# sha256sum where there is one (Linux, Git Bash on Windows), shasum on macOS: install.sh checks either with -c
if command -v sha256sum >/dev/null; then sha256sum "$archive"; else shasum -a 256 "$archive"; fi >"$archive.sha256"
echo "$archive"
