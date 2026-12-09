#!/usr/bin/env bash
# Smoke tests against production after a deploy (CI's smoke job, on main), so a release that breaks the app, the API,
# the public galleries or a build end to end fails main's CI, which the coordinator and talira infra hear about.
#
#   scripts/ci/smoke.sh wait <commit>        wait (up to SMOKE_WAIT minutes, default 15) until production serves the
#                                            commit or one after it
#   scripts/ci/smoke.sh pages                the app host, the API's status and a public gallery's manifest answer,
#                                            and the service worker comes with no-cache
#   scripts/ci/smoke.sh image <file>         write the smoke build's one PNG (the same bytes every run)
#   scripts/ci/smoke.sh verdict <build.json> the smoke build changed nothing (`visualci build show --json`)
#
# The build runs in docspring/visualci-smoke (its own project and upload-only token, VISUALCI_SMOKE_TOKEN), as build
# "smoke" on main. Its baseline was approved once; every run after must be "unchanged" (anything added, changed,
# removed or failed fails, an all-added build too, unless the repository variable SMOKE_ALLOW_NO_BASELINE is true).
set -euo pipefail
APP=${SMOKE_APP_URL:-https://app.visualci.com}
API=${SMOKE_API_URL:-https://api.visualci.com}
GALLERY=${SMOKE_GALLERY:-docspring/visualci}

get() { curl -fsS --max-time 20 --retry 3 --retry-all-errors "$@"; }

case ${1:?usage: smoke.sh wait|pages|image|verdict} in
  wait)
    sha=${2:?usage: smoke.sh wait <commit>}
    deadline=$(($(date +%s) + ${SMOKE_WAIT:-15} * 60))
    while [ "$(date +%s)" -lt "$deadline" ]; do
      live=$(get "$API/status" | jq -r '.commit // empty' || true)
      if [ -n "$live" ]; then
        # The same commit, or a later one of main's (another deploy overtook this one): it includes this commit
        if [ "$live" = "$sha" ] ||
           { git fetch -q origin "$live" 2>/dev/null && git merge-base --is-ancestor "$sha" "$live"; }; then
          echo "production serves $live, which includes $sha"
          exit 0
        fi
      fi
      echo "production serves ${live:-nothing}, not yet $sha; waiting"
      sleep 15
    done
    echo "::error::production ($API/status) didn't serve $sha within ${SMOKE_WAIT:-15} minutes: check the deploy (talira-ai/infra, ArgoCD)"
    exit 1
    ;;
  pages)
    status=$(get "$API/status")
    [ "$(jq -r .ok <<<"$status")" = true ] || { echo "::error::$API/status isn't ok: $status"; exit 1; }
    echo "API status ok, commit $(jq -r .commit <<<"$status")"
    # The app host's own page (its root sends a signed-out visitor to visualci.com)
    page=$(get "$APP/login")
    grep -q '<title>Sign in · VisualCI' <<<"$page" || { echo "::error::$APP/login isn't the sign-in page"; exit 1; }
    echo "app host serves its sign-in page"
    manifest=$(get "$APP/g/$GALLERY/gallery.json")
    jq -e 'type == "object"' >/dev/null <<<"$manifest" ||
      { echo "::error::$APP/g/$GALLERY/gallery.json isn't a JSON object"; exit 1; }
    echo "gallery manifest for $GALLERY is JSON"
    # Any HTTP client reaches the API and the public galleries: Python's urllib too, which Cloudflare's Browser Integrity
    # Check banned by its User-Agent (error 1010, 9 Dec 2026) until rules in talira-ai/infra (visualci-galleries.tf) let
    # api, mcp and /g/* GETs skip it. Its User-Agent is what BIC judges, so curl sends the same one. Once each, no retries.
    for url in "$API/status" "$APP/g/$GALLERY.json" "$APP/g/$GALLERY/gallery.json"; do
      code=$(curl -sS -o /dev/null -w '%{http_code}' --max-time 20 -A 'Python-urllib/3.14' "$url")
      [ "$code" = 200 ] ||
        { echo "::error::$url answers $code to Python's urllib (User-Agent Python-urllib/3.14), not 200: check Cloudflare's Browser Integrity Check rules (talira-ai/infra, visualci-galleries.tf)"; exit 1; }
    done
    echo "the API and gallery manifests answer Python's urllib"
    # The service worker as browsers get it, through Cloudflare: no-cache, or its kill switch and each new app shell
    # wait out whatever the edge says. The origin's own header is app/tests/app_shell.rs's; on 9 Dec 2026 the zone's
    # four-hour Browser Cache TTL replaced it with max-age=14400 (fixed by a cache rule in talira-ai/infra,
    # visualci-galleries.tf).
    worker=$(get -o /dev/null -D - "$APP/sw.js" | tr -d '\r' | awk 'tolower($1) == "cache-control:" { $1 = ""; sub(/^ /, ""); print }')
    [ "$worker" = no-cache ] ||
      { echo "::error::$APP/sw.js says cache-control: ${worker:-nothing}, not no-cache: check the Cloudflare cache rule for it"; exit 1; }
    echo "service worker is served no-cache"
    ;;
  image)
    out=${2:?usage: smoke.sh image <file>}
    # A 32x32 two-tone PNG, built here so the repository holds no binary for it
    python3 -I - "$out" <<'PY'
import struct, sys, zlib
w = h = 32
rows = b"".join(b"\x00" + b"".join((b"\x20\x60\xc0" if (x // 8 + y // 8) % 2 else b"\xf0\xf0\xf0") for x in range(w)) for y in range(h))
def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")
open(sys.argv[1], "wb").write(png)
PY
    ;;
  verdict)
    # The MCP tool's result: the build in structuredContent, or as JSON text in its first content item
    build=$(jq -c '.structuredContent // (.content[0].text | fromjson? // null)' "${2:?usage: smoke.sh verdict <build.json>}")
    [ "$(jq -r 'type' <<<"$build")" = object ] ||
      { echo "::error::visualci build show didn't return a build: $(head -c 500 "$2")"; exit 1; }
    jq '{number, state, conclusion, stats, url}' <<<"$build"
    [ "$(jq -r .state <<<"$build")" = completed ] ||
      { echo "::error::the smoke build didn't complete: $(jq -c '{state, error, error_code}' <<<"$build")"; exit 1; }
    stats=$(jq -c .stats <<<"$build")
    added=$(jq -r '.added // 0' <<<"$stats") changed=$(jq -r '.changed // 0' <<<"$stats")
    removed=$(jq -r '.removed // 0' <<<"$stats") failed=$(jq -r '.failed // 0' <<<"$stats")
    unchanged=$(jq -r '.unchanged // 0' <<<"$stats")
    url=$(jq -r '.url // empty' <<<"$build")
    if [ "$unchanged" -ge 1 ] && [ $((added + changed + removed + failed)) = 0 ]; then
      echo "smoke build unchanged: $url"
    elif [ "${SMOKE_ALLOW_NO_BASELINE:-}" = true ] && [ "$unchanged" = 0 ] && [ "$added" -ge 1 ] &&
         [ $((changed + removed + failed)) = 0 ]; then
      # Only while the repository variable SMOKE_ALLOW_NO_BASELINE is set, to start the project: an all-added build
      # otherwise means the baseline wasn't found, which is a regression this check is here to catch
      echo "::warning::no smoke baseline yet (SMOKE_ALLOW_NO_BASELINE): approve $url, then delete the variable"
    else
      echo "::error::the smoke build isn't unchanged (added $added, changed $changed, removed $removed, failed $failed): $url"
      exit 1
    fi
    ;;
  *) echo "unknown command $1" >&2; exit 2 ;;
esac
