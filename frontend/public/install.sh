#!/bin/sh
# Install the visualci CLI on Linux, macOS or Windows (Git Bash, as GitHub's Windows runners have):
#   curl -fsSL https://visualci.com/install.sh | sh
# Installs to $VISUALCI_INSTALL_DIR (default /usr/local/bin; VISUALCI_INSTALL_DIR=$HOME/.local/bin needs no sudo), from
# the latest GitHub release of DocSpring/visualci, or
# the release $VISUALCI_VERSION names (0.2.0 or v0.2.0), which CI should pin. $VISUALCI_SHA256 pins the download's
# checksum too (the release's .sha256 file for this platform): a download that doesn't match it is refused.
# Anywhere else: cargo install --git https://github.com/DocSpring/visualci visualci-cli
set -eu
dir=${VISUALCI_INSTALL_DIR:-/usr/local/bin}
case "${VISUALCI_VERSION:-latest}" in
  latest) releases=https://github.com/DocSpring/visualci/releases/latest/download ;;
  v*) releases=https://github.com/DocSpring/visualci/releases/download/$VISUALCI_VERSION ;;
  *) releases=https://github.com/DocSpring/visualci/releases/download/v$VISUALCI_VERSION ;;
esac
# Somewhere it can write, said before anything is downloaded: /usr/local/bin needs root on most machines, and install's
# own "Permission denied" doesn't say what to do instead.
probe=$dir
while [ ! -d "$probe" ]; do probe=$(dirname "$probe"); done
if [ ! -w "$probe" ]; then
  {
    echo "visualci: can't write to $probe, so visualci can't be installed in $dir."
    echo "Install it in your home folder instead, with no sudo, then put that folder on your PATH:"
    echo "  curl -fsSL https://visualci.com/install.sh | VISUALCI_INSTALL_DIR=\$HOME/.local/bin sh"
    echo "Or install it in $dir as root:"
    echo "  curl -fsSL https://visualci.com/install.sh | sudo sh"
  } >&2
  exit 1
fi
# CI's action-os job installs the archive it just packaged, from a file:// URL
releases=${VISUALCI_RELEASES_URL:-$releases}
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-musl ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  MINGW*-x86_64 | MSYS*-x86_64 | CYGWIN*-x86_64) target=x86_64-pc-windows-msvc ;;
  *)
    echo "visualci: no download for $(uname -s)-$(uname -m); build it with cargo install --git https://github.com/DocSpring/visualci visualci-cli" >&2
    exit 1
    ;;
esac
# Windows's release is a .zip holding visualci.exe; the others a .tar.gz holding visualci.
case $target in
  *-windows-*) archive=visualci-$target.zip exe=visualci.exe ;;
  *) archive=visualci-$target.tar.gz exe=visualci ;;
esac
check() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum -c "$1" >/dev/null; else shasum -a 256 -c "$1" >/dev/null; fi
}
# GitHub's release downloads fail now and then: a 403 that worked a moment later (9 Dec 2026), and 504s for longer
# than 6 seconds (10 Dec 2026), so each one gets six tries over about a minute (2, 4, 8, 16 and 30 s between them). A
# loop, because curl's --retry skips HTTP errors and --retry-all-errors needs curl 7.71.
fetch() {
  try=1
  for wait in 2 4 8 16 30; do
    curl -fsSL -o "$2" "$1" && return 0
    echo "visualci: downloading $1 failed (try $try of 6); trying again in ${wait}s" >&2
    try=$((try + 1))
    sleep "$wait"
  done
  curl -fsSL -o "$2" "$1"
}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
fetch "$releases/$archive" "$archive" || {
  echo "visualci: couldn't download $releases/$archive; build it with cargo install --git https://github.com/DocSpring/visualci visualci-cli" >&2
  exit 1
}
fetch "$releases/$archive.sha256" "$archive.sha256" || {
  echo "visualci: couldn't download $releases/$archive.sha256; build it with cargo install --git https://github.com/DocSpring/visualci visualci-cli" >&2
  exit 1
}
check "$archive.sha256"
if [ -n "${VISUALCI_SHA256:-}" ]; then
  echo "$VISUALCI_SHA256  $archive" > pinned.sha256
  check pinned.sha256 || {
    echo "visualci: $archive doesn't match VISUALCI_SHA256; not installing it" >&2
    exit 1
  }
fi
case $archive in
  *.zip)
    if command -v unzip >/dev/null 2>&1; then unzip -q "$archive"; else powershell.exe -NoProfile -Command "Expand-Archive -Path '$archive' -DestinationPath ."; fi
    ;;
  *) tar xzf "$archive" ;;
esac
mkdir -p "$dir"
# Never replaced without a word: say which version was there
if [ -e "$dir/$exe" ]; then
  old=$("$dir/$exe" --version 2>/dev/null | head -n 1) || true
  echo "visualci: replacing ${old:-the visualci} in $dir/$exe" >&2
fi
install -m 755 "visualci-$target/$exe" "$dir/$exe"
echo "visualci: installed in $dir/$exe" >&2
"$dir/$exe" --version
# Run by name only from a folder on the PATH, and only if no other visualci comes first
case ":$PATH:" in
  *":$dir:"* | *":$dir/:"*)
    found=$(command -v "$exe" 2>/dev/null) || true
    if [ -n "$found" ] && [ "$found" != "$dir/$exe" ]; then
      echo "visualci: $found comes first on your PATH, so \`visualci\` runs that one: remove it, or run $dir/$exe" >&2
    fi
    ;;
  *) echo "visualci: $dir isn't on your PATH: add it (export PATH=\"$dir:\$PATH\" in your shell's profile) to run visualci by name" >&2 ;;
esac
