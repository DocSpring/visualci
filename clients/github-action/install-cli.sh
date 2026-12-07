#!/usr/bin/env bash
# Install a visualci CLI release for the GitHub Action, checked before it runs: the archive comes straight from the
# GitHub release, and `gh attestation verify` proves DocSpring/visualci's release workflow built it (release.yml signs
# each archive's build provenance with Sigstore), so a release asset swapped after the fact, or a download changed on
# the way, is refused. Fails closed: no gh, no token, or no matching attestation means no CLI (sc-9474).
#
#   install-cli.sh <version> <install directory>
#
# GH_TOKEN: any token that can read the public repository (the job's GITHUB_TOKEN). VISUALCI_RELEASES_URL replaces the
# release's download URL (CI checks that an archive no release workflow built is refused).
set -euo pipefail
version=${1:?usage: install-cli.sh <version> <install directory>} dir=${2:?usage: install-cli.sh <version> <install directory>}
version=${version#v}
repo=DocSpring/visualci
releases=${VISUALCI_RELEASES_URL:-https://github.com/$repo/releases/download/v$version}
fail() {
  echo "::error title=VisualCI::$1" >&2
  exit 1
}

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-musl ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  MINGW*-x86_64 | MSYS*-x86_64 | CYGWIN*-x86_64) target=x86_64-pc-windows-msvc ;;
  *) fail "no visualci release for $(uname -s)-$(uname -m): build it and pass its path as the action's cli input" ;;
esac
case $target in
  *-windows-*) archive=visualci-$target.zip exe=visualci.exe ;;
  *) archive=visualci-$target.tar.gz exe=visualci ;;
esac

command -v gh >/dev/null 2>&1 ||
  fail "the visualci CLI is checked with the GitHub CLI (gh attestation verify), which this runner doesn't have: install gh, or pass a visualci binary as the action's cli input"
[ -n "${GH_TOKEN:-}" ] || fail "no token to check the visualci CLI's attestation with: pass github-token (the default is the job's GITHUB_TOKEN)"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL --retry 3 -o "$tmp/$archive" "$releases/$archive" ||
  fail "couldn't download $releases/$archive: is $version a visualci release (https://github.com/$repo/releases)?"
if ! out=$(gh attestation verify "$tmp/$archive" --repo "$repo" --signer-workflow "$repo/.github/workflows/release.yml" 2>&1); then
  echo "$out" >&2
  fail "$archive (visualci $version) has no attestation from $repo's release workflow, so it isn't installed. Releases before 0.2.34 have none: pin a later version. Otherwise the download isn't the one the release workflow built."
fi

cd "$tmp"
case $archive in
  *.zip)
    if command -v unzip >/dev/null 2>&1; then unzip -q "$archive"; else powershell.exe -NoProfile -Command "Expand-Archive -Path '$archive' -DestinationPath ."; fi
    ;;
  *) tar xzf "$archive" ;;
esac
mkdir -p "$dir"
install -m 755 "visualci-$target/$exe" "$dir/$exe"
"$dir/$exe" --version
