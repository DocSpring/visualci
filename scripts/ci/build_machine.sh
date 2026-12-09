#!/usr/bin/env bash
# Runs one of CI's Rust jobs for `mise run ci:lint` / `ci:test` on the build machine, through scripts/on-dev, never on
# the machine you typed it on: agents share their boxes, and a dozen sessions each compiling the workspace there at
# once starve them. on-dev holds a build slot while it builds (the one you hold already inside `fleetlayer lease run`,
# else the pool's or the host's, which it takes). On a machine that is itself the build host, VISUALCI_BUILD_HERE=1 runs
# the command where you are.
#
#   scripts/ci/build_machine.sh <on-dev command...>     (scripts/ci/build_machine.sh test, ... run scripts/ci/lint.sh)
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
if [ "${VISUALCI_BUILD_HERE-}" = 1 ]; then
  case $1 in
    test) shift; exec cargo test --locked --workspace --exclude visualci-app "$@" ;;
    run) shift; exec "$@" ;;
    *) echo "VISUALCI_BUILD_HERE=1 runs only on-dev's test and run commands here, not $1" >&2; exit 2 ;;
  esac
fi
exec scripts/on-dev "$@"
