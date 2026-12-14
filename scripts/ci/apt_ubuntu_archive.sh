#!/usr/bin/env bash
# Makes sure apt can install from Ubuntu's archive before Playwright installs its system packages
# (.github/actions/playwright). Twice in Dec 2026 a runner's apt read only packages.microsoft.com: apt-get update
# fetched nothing from Ubuntu, and `playwright install --with-deps` failed on every package ("Unable to locate package
# libopus0", runs 48394807574 and 48600397503). Nothing in the job had removed a source, so the runner image came up
# without one. This reads apt's lists and asks for a package every Playwright install needs; when apt can't find it,
# it adds Ubuntu's own archive (archive.ubuntu.com, the release's updates and security suites included) and reads the
# lists again. It fails when even that leaves the package missing.
#
# APT_SOURCES_DIR (default /etc/apt/sources.list.d) and PROBE_PACKAGE (libnss3) are for the tests.
set -euo pipefail
dir=${APT_SOURCES_DIR:-/etc/apt/sources.list.d}
probe=${PROBE_PACKAGE:-libnss3}
found() { grep -qE 'Candidate: [0-9]' <<<"$(apt-cache policy "$probe" 2>/dev/null)"; }
sudo apt-get update -qq || echo "apt-get update failed; checking what it could read"
if found; then
  echo "apt finds $probe in Ubuntu's archive"
  exit 0
fi
# shellcheck source=/dev/null
. "${OS_RELEASE:-/etc/os-release}"
c=$VERSION_CODENAME
echo "::warning::apt can't find $probe: adding Ubuntu's archive for $c ($dir/ubuntu-archive.sources)"
printf 'Types: deb\nURIs: http://archive.ubuntu.com/ubuntu\nSuites: %s %s-updates %s-security\nComponents: main universe restricted multiverse\nSigned-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n' "$c" "$c" "$c" |
  sudo tee "$dir/ubuntu-archive.sources" >/dev/null
sudo apt-get update -qq
found || { echo "::error::apt still can't find $probe after adding Ubuntu's archive"; exit 1; }
echo "apt finds $probe in Ubuntu's archive (archive.ubuntu.com)"
