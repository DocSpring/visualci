#!/usr/bin/env bash
# Makes apt read Ubuntu's archive, and only that, before a CI step installs packages with it (Playwright's
# `--with-deps`, git-lfs, musl-tools). Run it before every apt use in CI.
#
# 1. On GitHub's hosted runners it leaves out every source naming a host outside ubuntu.com (Microsoft's, the GitHub
#    CLI's, any PPA). apt-get update fails when any one source does: packages.microsoft.com answered 403 "no longer
#    signed" on 10 Dec 2026 (#758's queue run) and again on 14 Dec in the clients job (run 49194658315), which ran
#    Playwright's install without this. The runner's ubuntu.sources names no host (`mirror+file:`), so it stays. A
#    hosted runner is a fresh machine each time, so nothing is put back. Self-hosted runners' sources are left alone.
# 2. Twice in Dec 2026 a runner's apt read no Ubuntu source at all: apt-get update fetched nothing from Ubuntu, and
#    `playwright install --with-deps` failed on every package ("Unable to locate package libopus0", runs 48394807574
#    and 48600397503). So it asks apt for a package every install here can reach; when apt can't find it, it adds
#    Ubuntu's own archive (archive.ubuntu.com, the release's updates and security suites included) and reads the lists
#    again. It fails when even that leaves the package missing.
#
# APT_SOURCES_DIR (default /etc/apt/sources.list.d), PROBE_PACKAGE (libnss3) and OS_RELEASE are for the tests.
set -euo pipefail
dir=${APT_SOURCES_DIR:-/etc/apt/sources.list.d}
probe=${PROBE_PACKAGE:-libnss3}
found() { grep -qE 'Candidate: [0-9]' <<<"$(apt-cache policy "$probe" 2>/dev/null)"; }
if [ "${RUNNER_ENVIRONMENT:-}" = github-hosted ]; then
  for f in "$dir"/*; do
    [ -f "$f" ] || continue
    hosts=$(sudo grep -oE 'https?://[^/[:space:]]+' "$f" || true)
    [ -n "$hosts" ] && grep -qvE '(^|[/.])ubuntu\.com$' <<<"$hosts" || continue
    echo "apt: leaving out $f (a source outside Ubuntu's archive)"
    sudo rm -f "${f:?}"
  done
fi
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
