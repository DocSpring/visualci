#!/usr/bin/env bash
# `wrangler deploy` for visualci.com (ci.yml's site and site-gallery jobs, in frontend/site), tried up to three times
# when Cloudflare's API answered with a server error or the network failed. site-gallery on main failed on 14 Dec 2026
# after the upload had worked: "A request to the Cloudflare API (/zones) failed. unhandled server error [code: 500]".
# Any other failure (a bad token, a config error) ends it at once.
#
#   scripts/ci/wrangler_deploy.sh
#
# WRANGLER_RETRY_WAIT: seconds before the second try, doubled before the third (default 15; the tests set 0).
set -uo pipefail
wait=${WRANGLER_RETRY_WAIT:-15}
out=$(mktemp)
trap 'rm -f "$out"' EXIT
transient='\[code: 5[0-9][0-9]\]|fetch failed|ECONNRESET|ETIMEDOUT|EAI_AGAIN|socket hang up'
for attempt in 1 2 3; do
  npx --yes wrangler@4.168.0 deploy 2>&1 | tee "$out"
  status=${PIPESTATUS[0]}
  [ "$status" = 0 ] && exit 0
  grep -Eq "$transient" "$out" || exit "$status"
  [ "$attempt" = 3 ] && break
  echo "Cloudflare's API failed (try $attempt of 3); deploying again in $wait s"
  sleep "$wait"
  wait=$((wait * 2))
done
echo "::error::Cloudflare's API failed in 3 tries"
exit "$status"
