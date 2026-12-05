#!/usr/bin/env bash
# The renderer image against crates/visualci-renderer/tests/fixtures: each PDF must draw (with the pages and warnings
# below), or fail at once with a clear reason marked permanent, so the server doesn't draw it again (sc-10019). Runs
# `visualci-renderer draw` in the image with no network, as the renderers run. CI's images job runs it on every pull
# request; locally: scripts/ci/renderer-fixtures.sh <image>.
#
# Expectations, one a line: <fixture> draws <pages> <warning substring or ->, or <fixture> fails <error substring>.
set -euo pipefail

image=${1:?usage: renderer-fixtures.sh <renderer image>}
root=$(cd "$(dirname "$0")/../.." && pwd)
fixtures=$root/crates/visualci-renderer/tests/fixtures

expectations=$(cat <<'LIST'
da_name_objects.pdf draws 4 missing default appearance (/DA)
annots_indirect_array.pdf draws 1 -
form_field_kids.pdf draws 1 -
da_missing_font.pdf draws 1 naming a font the form doesn't have
page_2_fails.pdf draws 2 page 2 couldn't be drawn
no_page_draws.pdf fails no page could be drawn
not_a_pdf.pdf fails End-of-File
LIST
)

failed=0
listed=()
while read -r name outcome rest; do
  listed+=("$name")
  set +e
  out=$(docker run --rm --network none --read-only --tmpfs /tmp -v "$fixtures:/fixtures:ro" \
    --entrypoint /usr/local/bin/visualci-renderer "$image" draw "/fixtures/$name" --dpi 72 2>/dev/null)
  set -e
  if ! OUT=$out OUTCOME=$outcome REST=$rest python3 - "$name" <<'PY'; then
import json, os, sys
name, outcome, rest = sys.argv[1], os.environ["OUTCOME"], os.environ["REST"]
try:
    got = json.loads(os.environ["OUT"].strip().splitlines()[-1])
except (IndexError, ValueError):
    sys.exit(f"{name}: no JSON from the renderer: {os.environ['OUT']!r}")
problems = []
if outcome == "draws":
    pages, _, warning = rest.partition(" ")
    if "error" in got:
        problems.append(f"failed: {got['error']}")
    else:
        if len(got["pages"]) != int(pages):
            problems.append(f"{len(got['pages'])} pages, expected {pages}")
        warnings = got.get("warnings", [])
        if warning == "-" and warnings:
            problems.append(f"unexpected warnings {warnings}")
        if warning != "-" and not any(warning in w for w in warnings):
            problems.append(f"no warning with {warning!r}: {warnings}")
else:
    if "error" not in got:
        problems.append(f"drew {len(got['pages'])} pages, expected a failure")
    else:
        if not got.get("permanent"):
            problems.append(f"failure isn't permanent (it would be retried): {got['error']}")
        if rest not in got["error"]:
            problems.append(f"error doesn't say {rest!r}: {got['error']}")
        if got.get("seconds", 0) > 30:
            problems.append(f"took {got['seconds']:.0f}s to fail")
print(f"{name}: {'ok' if not problems else 'FAILED'} {json.dumps(got)}")
for p in problems:
    print(f"  {p}")
sys.exit(1 if problems else 0)
PY
    failed=1
  fi
done <<<"$expectations"

# Every fixture has an expectation.
for f in "$fixtures"/*.pdf; do
  name=$(basename "$f")
  if [[ ! " ${listed[*]} " =~ \ $name\  ]]; then
    echo "$name: no expectation in $0"
    failed=1
  fi
done
exit $failed
