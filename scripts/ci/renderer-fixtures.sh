#!/usr/bin/env bash
# The renderer image against crates/visualci-renderer/tests/fixtures: each PDF must draw (with the pages and warnings
# below), or fail at once with a clear reason marked permanent, so the server doesn't draw it again (sc-10019). Runs
# `visualci-renderer draw` in the image with no network, as the renderers run. CI's images job runs it on every pull
# request; locally: scripts/ci/renderer-fixtures.sh <image>.
#
# Expectations, one a line: <fixture> draws <pages> <warning substring or ->, <fixture> fails <error substring>, or
# <fixture> encrypted (no pages, reported as encrypted with its warning, so the server compares it by its bytes;
# sc-10424), or <fixture> empty (a PDF with no pages: none, reported as empty with its warning, not a failure). Office
# documents (office/) are converted to PDFs first, with the image's LibreOffice (sc-12360). Every run has a made-up
# token in the renderer's environment, which no page may show. The office/external_image fixtures name an image on
# http://listener:47123: they run with a network, where `listener` is a server this script starts in a container, and
# that server must get no request from them (the renderer runs LibreOffice with no network).
#
# They draw at 140 DPI, a project's default. With RENDERER_PAGES=<dir>, each page drawn goes to
# <dir>/<fixture>/page-<n>.png, which CI's images job sends to VisualCI as the `renderer` build: a change to the image
# (PDFBox, MuPDF, LibreOffice, fonts) that moves pixels shows up there for review.
set -euo pipefail

image=${1:?usage: renderer-fixtures.sh <renderer image>}
root=$(cd "$(dirname "$0")/../.." && pwd)
fixtures=$root/crates/visualci-renderer/tests/fixtures
pages=${RENDERER_PAGES:-}
if [[ -n $pages ]]; then
  rm -rf "$pages"
  mkdir -p "$pages"
  pages=$(cd "$pages" && pwd)
fi

expectations=$(cat <<'LIST'
da_name_objects.pdf draws 4 missing default appearance (/DA)
annots_indirect_array.pdf draws 1 -
form_field_kids.pdf draws 1 -
da_missing_font.pdf draws 1 naming a font the form doesn't have
page_2_fails.pdf draws 2 page 2 couldn't be drawn
no_page_draws.pdf fails no page could be drawn
not_a_pdf.pdf fails End-of-File
nested_forms.pdf draws 1 past the 20,000 a page may ask for
owner_password_only.pdf draws 1 -
user_password.pdf encrypted
public_key.pdf encrypted
text_lines.pdf draws 1 -
empty.pdf empty
office/letter.docx draws 2 -
office/letter.odt draws 2 -
office/sheet.xlsx draws 1 -
office/sheet.ods draws 1 -
office/deck.pptx draws 2 -
office/deck.odp draws 2 -
office/links_to_local_files.odt draws 1 -
office/external_image.docx draws 1 -
office/external_image.odt draws 1 -
office/not_office.zip fails not a DOCX, XLSX, PPTX, ODT, ODS or ODP document
LIST
)

# Each run's stderr, kept for when it prints no JSON (with docker's exit status): the renderer's own errors, or
# docker's (an image it couldn't start, a container killed for memory: 137).
stderr=$(mktemp)
canary=renderer-token-canary-$RANDOM$RANDOM
# The server the external_image fixtures name: a container on a network of its own (whatever runs Docker, the CI
# runner's own host included), printing each request's first line to its log. Perl's sockets, from the image itself.
net=visualci-fixtures-$$-$RANDOM
listener=$net-listener
trap 'rm -f "$stderr"; docker rm -f "$listener" >/dev/null 2>&1 || true; docker network rm "$net" >/dev/null 2>&1 || true' EXIT
docker network create "$net" >/dev/null
docker run -d --name "$listener" --network "$net" --network-alias listener --read-only --entrypoint perl "$image" \
  -MIO::Socket::INET -e '$| = 1; my $s = IO::Socket::INET->new(LocalPort => 47123, Listen => 16, ReuseAddr => 1) or die $!;
    while (my $c = $s->accept) { my $line = <$c>; print $line; print $c "HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\n\r\n"; close $c }' \
  >/dev/null
reach=(--network "$net")
requests() { docker logs "$listener" 2>&1; }
# The check means something only if a container can reach the server: one request from curl, which must arrive
for _ in 1 2 3 4 5 6 7 8 9 10; do
  docker run --rm "${reach[@]}" --entrypoint curl "$image" -s -o /dev/null -m 5 http://listener:47123/reachable \
    && break
  sleep 1
done
if ! grep -q "GET /reachable" <<<"$(requests)"; then
  echo "::error::a container can't reach the listener (port 47123), so the external_image fixtures prove nothing"
  exit 1
fi

failed=()
listed=()
while read -r name outcome rest; do
  listed+=("$name")
  set +e
  network=(--network none)
  [[ $name == office/external_image.* ]] && network=("${reach[@]}")
  # The image's user (uid 10001) writes the pages, into a folder it can write to
  mount=() save=() saved=
  if [[ -n $pages && $outcome == draws ]]; then
    saved=$pages/$name
    mkdir -p "$saved"
    chmod 777 "$saved"
    mount=(-v "$saved:/out") save=(--out /out)
  fi
  # The renderer's token is in its environment, as in a real renderer: no document may get it onto a page
  out=$(docker run --rm "${network[@]}" --read-only --tmpfs /tmp -v "$fixtures:/fixtures:ro" -e VISUALCI_RENDERER_TOKEN="$canary" \
    "${mount[@]}" --entrypoint /usr/local/bin/visualci-renderer "$image" draw "/fixtures/$name" --dpi 140 "${save[@]}" \
    2>"$stderr")
  status=$?
  set -e
  if ! CANARY=$canary SAVED=$saved OUT=$out STATUS=$status ERR=$(tail -c 2000 "$stderr") OUTCOME=$outcome REST=$rest python3 - "$name" <<'PY'; then
import json, os, sys
name, outcome, rest = sys.argv[1], os.environ["OUTCOME"], os.environ["REST"]
try:
    got = json.loads(os.environ["OUT"].strip().splitlines()[-1])
except (IndexError, ValueError):
    sys.exit(f"{name}: FAILED: no JSON from the renderer (docker run exited {os.environ['STATUS']}): "
             f"stdout {os.environ['OUT']!r}, stderr's end {os.environ['ERR']!r}")
problems = []
if os.environ["CANARY"] in os.environ["OUT"]:
    problems.append("the renderer's token is on a page")
if outcome == "encrypted":
    if "error" in got:
        problems.append(f"failed: {got['error']}")
    else:
        if not got.get("encrypted"):
            problems.append("not reported as encrypted")
        if got["pages"]:
            problems.append(f"{len(got['pages'])} pages, expected none")
        if not any(w.startswith("encrypted:") for w in got.get("warnings", [])):
            problems.append(f"no encrypted warning: {got.get('warnings')}")
elif outcome == "empty":
    if "error" in got:
        problems.append(f"failed: {got['error']}")
    else:
        if not got.get("empty"):
            problems.append("not reported as empty")
        if got["pages"]:
            problems.append(f"{len(got['pages'])} pages, expected none")
        if not any(w.startswith("empty:") for w in got.get("warnings", [])):
            problems.append(f"no empty warning: {got.get('warnings')}")
elif outcome == "draws":
    pages, _, warning = rest.partition(" ")
    if "error" in got:
        problems.append(f"failed: {got['error']}")
    else:
        if len(got["pages"]) != int(pages):
            problems.append(f"{len(got['pages'])} pages, expected {pages}")
        if os.environ["SAVED"]:
            pngs = sorted(os.listdir(os.environ["SAVED"]))
            if pngs != sorted(f"page-{i}.png" for i in range(1, len(got["pages"]) + 1)):
                problems.append(f"saved {pngs}, expected a PNG for each of its {len(got['pages'])} pages")
        warnings = got.get("warnings", [])
        if warning == "-" and warnings:
            problems.append(f"unexpected warnings {warnings}")
        if warning != "-" and not any(warning in w for w in warnings):
            problems.append(f"no warning with {warning!r}: {warnings}")
        # An Office document's text comes from its converted PDF, for the text diff (sc-12360); the linked sections'
        # placeholders stay, never the files they name
        if name.startswith("office/") and not all(p.get("text") for p in got["pages"]):
            problems.append("a page with no text")
        if name == "office/links_to_local_files.odt" and "placeholder2" not in got["pages"][0].get("text", ""):
            problems.append(f"the linked sections' placeholders aren't on the page: {got['pages'][0].get('text')!r}")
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
    failed+=("$name")
  fi
done <<<"$expectations"

# LibreOffice fetched nothing the external_image fixtures name.
fetched=$(requests | grep -v "GET /reachable" || true)
if [[ -n $fetched ]]; then
  echo "office/external_image: FAILED: the listener got requests:"
  echo "$fetched"
  failed+=("office/external_image (fetched)")
else
  echo "office/external_image: ok, the listener got no request"
fi

# Text positions for pdf_text_patterns (sc-10701): `--layout` reads each line's box and characters with MuPDF, within
# its memory limit (prlimit), in the image as it runs.
set +e
out=$(docker run --rm --network none --read-only --tmpfs /tmp -v "$fixtures:/fixtures:ro" \
  --entrypoint /usr/local/bin/visualci-renderer "$image" draw /fixtures/text_lines.pdf --dpi 144 --layout 2>"$stderr")
status=$?
set -e
if ! OUT=$out STATUS=$status ERR=$(tail -c 2000 "$stderr") python3 - <<'PY'; then
import json, os, sys
try:
    got = json.loads(os.environ["OUT"].strip().splitlines()[-1])
except (IndexError, ValueError):
    sys.exit(f"text_lines.pdf --layout: FAILED: no JSON from the renderer (docker run exited {os.environ['STATUS']}): "
             f"stdout {os.environ['OUT']!r}, stderr's end {os.environ['ERR']!r}")
problems = [f"warnings {got['warnings']}"] if got.get("warnings") else []
layout = json.loads(got["pages"][0]["layout"] or "{}") if got.get("pages") else {}
lines = {l["t"]: l for l in layout.get("lines", [])}
first = lines.get("Generated 2026-12-07 at 0x7f3a2b")
if not first:
    problems.append(f"no line 'Generated 2026-12-07 at 0x7f3a2b' in {list(lines)}")
elif first["b"][0] != 144 or len(first["x"]) != len(first["t"]) + 1:
    problems.append(f"the line isn't at 144 DPI's pixels, a left edge per character: {first}")
print(f"text_lines.pdf --layout: {'ok' if not problems else 'FAILED'}")
for p in problems:
    print(f"  {p}")
sys.exit(1 if problems else 0)
PY
  failed+=("text_lines.pdf --layout")
fi

# Every fixture has an expectation.
for f in "$fixtures"/*.pdf; do
  name=$(basename "$f")
  if [[ ! " ${listed[*]} " =~ \ $name\  ]]; then
    echo "$name: no expectation in $0"
    failed+=("$name (no expectation)")
  fi
done

# Say which failed at the end too: a failure early on is easy to miss above a screenful of ok lines.
if ((${#failed[@]})); then
  joined=$(printf '%s, ' "${failed[@]}")
  echo "::error::renderer fixtures failed: ${joined%, } (each one's lines above say why)"
  exit 1
fi
echo "renderer fixtures: all ${#listed[@]} fixtures and the --layout check ok"
