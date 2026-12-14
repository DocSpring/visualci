#!/usr/bin/env bash
# zizmor with its online audits (scripts/ci/security.sh, on pull requests), tried up to three times when it couldn't
# reach GitHub's API. Those audits ask api.github.com about each pinned action, and one request that failed on the
# network ("request error while accessing GitHub API") stopped the whole run with no finding: CI / security failed
# #850 that way on 13 Dec 2026. A finding, or any other failure, ends it at once.
#
#   scripts/ci/zizmor_online.sh [zizmor's arguments]
#
# ZIZMOR_RETRY_WAIT: seconds before the second try, doubled before the third (default 10; the tests set 0).
set -uo pipefail
wait=${ZIZMOR_RETRY_WAIT:-10}
out=$(mktemp)
trap 'rm -f "$out"' EXIT
for attempt in 1 2 3; do
  zizmor "$@" >"$out" 2>&1
  status=$?
  cat "$out"
  [ "$status" = 0 ] && exit 0
  grep -q 'request error while accessing GitHub API' "$out" || exit "$status"
  [ "$attempt" = 3 ] && break
  echo "zizmor couldn't reach GitHub's API (try $attempt of 3); trying again in $wait s"
  sleep "$wait"
  wait=$((wait * 2))
done
echo "zizmor couldn't reach GitHub's API in 3 tries"
exit "$status"
