#!/bin/sh
# Install the visualci CLI on Linux or macOS: curl -fsSL https://visualci.com/install.sh | sh
# Installs to $VISUALCI_INSTALL_DIR (default /usr/local/bin).
# Linux x86_64 downloads from $VISUALCI_API_URL (default https://visualci.com), so CI runners need no access to GitHub.
# Linux aarch64 and macOS download the latest GitHub release of DocSpring/visualci.
# Anywhere else: cargo install --git https://github.com/DocSpring/visualci visualci-cli
set -eu
server=${VISUALCI_API_URL:-https://visualci.com}
dir=${VISUALCI_INSTALL_DIR:-/usr/local/bin}
releases=https://github.com/DocSpring/visualci/releases/latest/download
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
if [ "$target" = x86_64-unknown-linux-musl ]; then
  curl -fsSL --retry 3 -o "visualci-$target" "$server/cli/visualci-$target"
  curl -fsSL --retry 3 -o "visualci-$target.sha256" "$server/cli/visualci-$target.sha256"
  check "visualci-$target.sha256"
  bin="visualci-$target"
else
  curl -fsSL --retry 3 -o "visualci-$target.tar.gz" "$releases/visualci-$target.tar.gz" || {
    echo "visualci: couldn't download $releases/visualci-$target.tar.gz; build it with cargo install --git https://github.com/DocSpring/visualci visualci-cli" >&2
    exit 1
  }
  curl -fsSL --retry 3 -o "visualci-$target.tar.gz.sha256" "$releases/visualci-$target.tar.gz.sha256"
  check "visualci-$target.tar.gz.sha256"
  tar xzf "visualci-$target.tar.gz"
  bin="visualci-$target/visualci"
fi
mkdir -p "$dir"
install -m 755 "$bin" "$dir/visualci"
"$dir/visualci" --version
