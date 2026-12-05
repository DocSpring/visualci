#!/bin/sh
# Install the visualci CLI on Linux or macOS: curl -fsSL https://visualci.com/install.sh | sh
# Installs to $VISUALCI_INSTALL_DIR (default /usr/local/bin), from the latest GitHub release of DocSpring/visualci, or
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
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64 | Linux-amd64) target=x86_64-unknown-linux-musl ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  *)
    echo "visualci: no download for $(uname -s)-$(uname -m); build it with cargo install --git https://github.com/DocSpring/visualci visualci-cli" >&2
    exit 1
    ;;
esac
check() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum -c "$1" >/dev/null; else shasum -a 256 -c "$1" >/dev/null; fi
}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
curl -fsSL --retry 3 -o "visualci-$target.tar.gz" "$releases/visualci-$target.tar.gz" || {
  echo "visualci: couldn't download $releases/visualci-$target.tar.gz; build it with cargo install --git https://github.com/DocSpring/visualci visualci-cli" >&2
  exit 1
}
curl -fsSL --retry 3 -o "visualci-$target.tar.gz.sha256" "$releases/visualci-$target.tar.gz.sha256"
check "visualci-$target.tar.gz.sha256"
if [ -n "${VISUALCI_SHA256:-}" ]; then
  echo "$VISUALCI_SHA256  visualci-$target.tar.gz" > pinned.sha256
  check pinned.sha256 || {
    echo "visualci: visualci-$target.tar.gz doesn't match VISUALCI_SHA256; not installing it" >&2
    exit 1
  }
fi
tar xzf "visualci-$target.tar.gz"
bin="visualci-$target/visualci"
mkdir -p "$dir"
install -m 755 "$bin" "$dir/visualci"
"$dir/visualci" --version
