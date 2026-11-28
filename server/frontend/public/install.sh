#!/bin/sh
# Install the visualci CLI on Linux x86_64: curl -fsSL https://visualci.com/install.sh | sh
# Installs to $VISUALCI_INSTALL_DIR (default /usr/local/bin), from $VISUALCI_API_URL (default https://visualci.com).
# Other platforms: build it with `cargo install --git https://github.com/DocSpring/visualci visualci-cli`.
set -eu
server=${VISUALCI_API_URL:-https://visualci.com}
dir=${VISUALCI_INSTALL_DIR:-/usr/local/bin}
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target=x86_64-unknown-linux-musl ;;
  *) echo "visualci: no download for $(uname -s)-$(uname -m) yet; build it with cargo (see this script)" >&2; exit 1 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
curl -fsSL --retry 3 -o "visualci-$target" "$server/cli/visualci-$target"
curl -fsSL --retry 3 -o "visualci-$target.sha256" "$server/cli/visualci-$target.sha256"
sha256sum -c "visualci-$target.sha256" >/dev/null
install -m 755 "visualci-$target" "$dir/visualci"
"$dir/visualci" --version
