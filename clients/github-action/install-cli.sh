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
#
# A Linux runner without gh (a job's `container:` image, such as Playwright's or node's), or whose gh can't check the
# attestation (too old), gets the GitHub CLI release pinned here, checked against its pinned SHA-256s, in the temporary
# directory. Renovate opens a pull request when gh has a
# new release (renovate.json's customManagers): put that release's SHA-256s (gh_<version>_checksums.txt) in the same
# pull request; CI's action-container job fails until the amd64 one matches (nothing in CI runs the arm64 one).
set -euo pipefail
gh_version=2.106.1 # renovate: datasource=github-releases depName=cli/cli
gh_sha256_linux_amd64=1bbab1a7006c882dcfb729ea48dd592958b0a681b38da26692018f941955266d
gh_sha256_linux_arm64=b661012cb007e5bb27ddc95946c1a4280d266f93af0c99cae7623b7480b72024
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

[ -n "${GH_TOKEN:-}" ] || fail "no token to check the visualci CLI's attestation with: pass github-token (the default is the job's GITHUB_TOKEN)"
sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

# Each download gets six tries over about a minute, as in install.sh (which says why)
fetch() {
  n=1
  for wait in 2 4 8 16 30; do
    curl -fsSL -o "$2" "$1" && return 0
    echo "visualci: downloading $1 failed (try $n of 6); trying again in ${wait}s" >&2
    n=$((n + 1)) && sleep "$wait"
  done
  curl -fsSL -o "$2" "$1"
}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# The GitHub CLI release pinned above, for a Linux runner whose gh is missing or too old to check attestations.
pinned_gh() {
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64 | Linux-amd64) arch=amd64 want=$gh_sha256_linux_amd64 ;;
    Linux-aarch64 | Linux-arm64) arch=arm64 want=$gh_sha256_linux_arm64 ;;
    *) return 1 ;;
  esac
  name=gh_${gh_version}_linux_$arch
  fetch "https://github.com/cli/cli/releases/download/v$gh_version/$name.tar.gz" "$tmp/$name.tar.gz" ||
    fail "downloading the GitHub CLI ($gh_version) to check the visualci CLI with failed"
  [ "$(sha256 "$tmp/$name.tar.gz")" = "$want" ] || fail "the GitHub CLI download ($name.tar.gz) doesn't match its pinned SHA-256: not using it"
  tar xzf "$tmp/$name.tar.gz" -C "$tmp"
  gh=$tmp/$name/bin/gh
}
gh=gh
if ! command -v gh >/dev/null 2>&1; then
  pinned_gh || fail "the visualci CLI is checked with the GitHub CLI (gh attestation verify), which this runner doesn't have: install gh, or pass a visualci binary as the action's cli input"
fi

fetch "$releases/$archive" "$tmp/$archive" ||
  fail "couldn't download $releases/$archive: is $version a visualci release (https://github.com/$repo/releases)? Windows has releases from 0.2.35."
# Signed by release.yml run from main or a release tag, on GitHub's own runners.
identity="^https://github\\.com/$repo/\\.github/workflows/release\\.yml@refs/(heads/main|tags/v[0-9]+\\.[0-9]+\\.[0-9]+)\$"
verified=false
out=$("$gh" attestation verify "$tmp/$archive" --repo "$repo" --cert-identity-regex "$identity" --deny-self-hosted-runners 2>&1) && verified=true
# A runner's own gh can be too old for `gh attestation`, or for Sigstore's current keys: on Linux, try the pinned one.
if [ "$verified" = false ] && [ "$gh" = gh ]; then
  case $out in
    *"HTTP 404"*) ;;
    *)
      if pinned_gh; then
        echo "The runner's gh couldn't check the attestation, so gh $gh_version does:" >&2
        echo "$out" >&2
        out=$("$gh" attestation verify "$tmp/$archive" --repo "$repo" --cert-identity-regex "$identity" --deny-self-hosted-runners 2>&1) && verified=true
      fi
      ;;
  esac
fi
if [ "$verified" = false ]; then
  echo "$out" >&2
  case $out in
    *"HTTP 404"*) fail "$archive (visualci $version) has no attestation from $repo's release workflow, so it isn't installed. Releases before 0.2.34 have none: pin a later version. Otherwise the download isn't the one the release workflow built." ;;
    *) fail "$archive (visualci $version) failed its attestation check (gh's output above), so it isn't installed. Either it isn't signed by $repo's release workflow (release.yml on main or a release tag, on a GitHub-hosted runner), or the check couldn't run: check github-token, that the runner can reach api.github.com and Sigstore (tuf-repo-cdn.sigstore.dev), and that its gh is 2.106 or later." ;;
  esac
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
