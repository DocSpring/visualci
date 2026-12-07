# shellcheck shell=bash
# shellcheck disable=SC2154 # url, project_token and VISUALCI_RENDERER_VERSION come from preview.sh
# #438's preview (scripts/agents/preview.sh): a project whose ignore rule masks a PDF's footer time and object address
# (pdf_text_patterns), and a build where the time and the address changed and a paragraph was added.
# The preview has no renderer, so this script draws the pages and acts as one through the renderer API: the time and
# address are hatched as masked text (hover one for its pattern), and only the new paragraph is a change.
project acme/pdf-text-preview
mcp update_project '{"project":"acme/pdf-text-preview","ignore_rules":[{"snapshots":"reports/**","pdf_text_patterns":["\\d{2}:\\d{2}","0x[0-9a-f]+"]}]}' >/dev/null
work=$1
renderer=(-H "authorization: Bearer preview-renderer-token" -H 'content-type: application/json')

# A PDF whose text is `$2` (it only needs a fingerprint of its own: the pages come from page_png below).
pdf() {
  python3 -I - "$@" <<'PY'
import sys
path, text = sys.argv[1], sys.argv[2].encode()
content = b"BT /F1 12 Tf 72 720 Td (" + text + b") Tj ET"
objs = [b"<< /Type /Catalog /Pages 2 0 R >>", b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
out, offsets = bytearray(b"%PDF-1.4\n"), []
for i, o in enumerate(objs):
    offsets.append(len(out)); out += b"%d 0 obj\n" % (i + 1) + o + b"\nendobj\n"
x = len(out)
out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1) + b"".join(b"%010d 00000 n \n" % o for o in offsets)
out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, x)
open(path, "wb").write(out)
PY
}

# page_png <file> <layout file> base|head: a 600 x 800 report page, bars for text, and its layout (each line's box, text
# and character edges) as the renderer reads it.
page_png() {
  python3 -I - "$@" <<'PY'
import json, struct, sys, zlib
path, layout_path, side = sys.argv[1], sys.argv[2], sys.argv[3]
head = side == "head"
w, h = 600, 800
px = [[(255, 255, 255)] * w for _ in range(h)]
def box(x0, y0, x1, y1, c):
    for y in range(max(0, y0), min(h, y1)):
        for x in range(max(0, x0), min(w, x1)):
            px[y][x] = c
lines = []
def text(t, x, top, step, glyphs):
    # glyphs: (first, last, colour) runs of characters drawn as bars, as text would be.
    for a, b, c in glyphs:
        box(x + a * step, top + 2, x + b * step - 1, top + 14, c)
    lines.append({"b": [x, top, x + len(t) * step, top + 16], "t": t, "x": [x + i * step for i in range(len(t) + 1)]})
ink, grey = (40, 44, 56), (150, 156, 170)
box(60, 50, 380, 80, ink)                                         # the title
for i in range(8):                                                # the body
    box(60, 120 + i * 28, 540 - (i % 3) * 60, 134 + i * 28, grey)
address = "0x7f3a2b10c0" if head else "0x7f00aa31d8"
line = f"style=<ParagraphStyle object at {address}>"
at = line.index("0x")
text(line, 60, 380, 9, [(0, at, grey), (at, at + len(address), (180, 60, 70) if head else (60, 90, 180)),
                        (at + len(address), len(line), grey)])
if head:
    box(60, 470, 470, 484, grey)                                  # a new paragraph: the real change
time = "09:41" if head else "09:14"
text(f"Generated 2026-12-07 {time}", 60, 740, 9, [(0, 21, grey), (21, 26, (180, 60, 70) if head else (60, 90, 180))])
rows = b"".join(b"\x00" + b"".join(bytes(c) for c in row) for row in px)
def chunk(k, d):
    return struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d) & 0xFFFFFFFF)
open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                      + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))
open(layout_path, "w").write(json.dumps({"lines": lines}))
PY
}

# render_next <png> <layout file> <text> <fingerprint char>: claim the next render as a renderer that reads layouts,
# upload its page and complete it.
render_next() {
  local png=$1 layout=$2 text=$3 fp job id token sha url_json url_put
  fp=$(printf "%064d" 0 | tr 0 "$4")
  for _ in $(seq 1 60); do
    job=$(curl -fsS "${renderer[@]}" "$url/internal/renderer/claim" -d '{"renderer_version":"'"$VISUALCI_RENDERER_VERSION"'","text_layout":true}')
    grep -q '"id"' <<<"$job" && break
    sleep 1
  done
  id=$(python3 -I -c 'import json,sys; print(json.load(sys.stdin)["job"]["id"])' <<<"$job")
  token=$(python3 -I -c 'import json,sys; print(json.load(sys.stdin)["job"]["token"])' <<<"$job")
  sha=$(sha256sum "$png" | cut -d' ' -f1)
  url_json=$(curl -fsS "${renderer[@]}" -H "x-render-token: $token" "$url/internal/renderer/renders/$id/uploads" \
    -d '{"files":[{"sha256":"'"$sha"'","size":'"$(stat -c %s "$png")"',"content_type":"image/png"}]}')
  url_put=$(python3 -I -c 'import json,sys; print(json.load(sys.stdin)["upload_urls"].get(sys.argv[1], ""))' "$sha" <<<"$url_json")
  [ -n "$url_put" ] && curl -fsS -X PUT -H 'content-type: image/png' --data-binary "@$png" "$url_put" >/dev/null
  python3 -I - "$png" "$layout" "$text" "$fp" "$sha" >"$work/complete.json" <<'PY'
import hashlib, json, sys
png, layout, text, fp, sha = sys.argv[1:]
pixels = hashlib.sha256(open(png, "rb").read() + b"pixels").hexdigest()
print(json.dumps({"pages": [{"image": sha, "image_fingerprint": pixels, "fingerprint": fp, "width": 600, "height": 800,
                             "text": text, "layout": open(layout).read()}], "document_fingerprint": fp}))
PY
  curl -fsS "${renderer[@]}" -H "x-render-token: $token" "$url/internal/renderer/renders/$id/complete" \
    -d "@$work/complete.json" >/dev/null
}

# send_pdf <commit> <side>: a build of reports/invoice.pdf on main, its page drawn here.
send_pdf() {
  local commit=$1 side=$2 dir=$work/$2 id
  mkdir -p "$dir/reports"
  pdf "$dir/reports/invoice.pdf" "invoice $side"
  page_png "$work/$side.png" "$work/$side.json" "$side"
  export CI=true VISUALCI_API_URL=$url VISUALCI_TOKEN=$project_token VISUALCI_BRANCH=main VISUALCI_COMMIT=$commit
  unset VISUALCI_PR VISUALCI_BASE_BRANCH
  id=$(./visualci build create 2>/dev/null)
  VISUALCI_BUILD_ID=$id ./visualci upload "$dir" >/dev/null 2>&1
  VISUALCI_BUILD_ID=$id ./visualci build finalize >/dev/null 2>&1 || true
  local time address
  if [ "$side" = head ]; then time=09:41 address=0x7f3a2b10c0; else time=09:14 address=0x7f00aa31d8; fi
  render_next "$work/$side.png" "$work/$side.json" \
    "Report\nstyle=<ParagraphStyle object at $address>\nGenerated 2026-12-07 $time" "$([ "$side" = head ] && echo e || echo b)"
  # Compared once its snapshot has a final state.
  for _ in $(seq 1 60); do
    curl -fsS -H "authorization: Bearer $project_token" "$url/api/v1/builds/$id" | python3 -I -c '
import json, sys
states = [s["state"] for s in json.load(sys.stdin).get("snapshots", [])]
sys.exit(0 if states and all(s in ("added", "changed", "unchanged", "failed") for s in states) else 1)' && break
    sleep 1
  done
  curl -fsS -H "authorization: Bearer $project_token" "$url/api/v1/builds/$id" |
    python3 -I -c 'import json,sys; print(json.load(sys.stdin)["number"])'
}

first=$(send_pdf a000001 base)
approve "$first" || true
second=$(send_pdf b000002 head)
echo "build #$second: the footer time and the object address are masked text (hover a hatched area); the new paragraph is the change."
open_at "/acme/pdf-text-preview/builds/$second"
