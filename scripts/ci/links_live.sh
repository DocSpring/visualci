#!/usr/bin/env bash
# The Audit workflow's links job: lychee over every page in the file it's given (lychee.toml's settings). lychee tries
# a failed link again 3 times about a second apart, which a blip of a few seconds outlasts (3 app.visualci.com
# screenshots, "Connection failed", run 50974441735, 22 Dec 2026). So the links that failed or timed out are checked
# once more, alone, after LINKS_RETRY_WAIT seconds (60 by default), and only that second answer counts.
set -euo pipefail

pages=${1:?usage: links_live.sh <file listing the pages>}
wait=${LINKS_RETRY_WAIT:-60}
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT

status=0
lychee --format json --output "$work/report.json" --files-from "$pages" || status=$?
[ "$status" -eq 0 ] && { echo "Every link answered."; exit 0; }
# 2 is "some links failed"; anything else is lychee itself failing, which a second pass wouldn't fix
[ "$status" -eq 2 ] || exit "$status"

# The failed links, one a line, for the second pass; and each with the page it's on, for the log
python3 - "$work/report.json" "$work/failed.txt" >"$work/where.txt" <<'PY'
import json, sys
report = json.load(open(sys.argv[1]))
failed = sorted({(link["url"], page) for key in ("error_map", "timeout_map")
                 for page, links in report.get(key, {}).items() for link in links})
open(sys.argv[2], "w").write("".join(f"{url}\n" for url in sorted({url for url, _ in failed})))
print("".join(f"{url} (on {page})\n" for url, page in failed), end="")
PY
count=$(grep -c . "$work/failed.txt" || true)
[ "$count" -gt 0 ] || { echo "::error::lychee failed without naming a link"; exit 1; }
echo "$count link(s) failed; checking them again in ${wait}s:"
cat "$work/where.txt"
sleep "$wait"
lychee --format compact "$work/failed.txt"
