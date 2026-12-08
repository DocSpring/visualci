# shellcheck shell=bash disable=SC2154  # name, app_port, root, base and db are preview.sh's
# #475's preview (scripts/agents/preview.sh): a two-page scan whose OCR layer (invisible text over the scanned image)
# was redone. Page 1's OCR text changed ("text changed", with its text diff); page 2's has the same words, placed
# slightly differently ("same pixels"). Both draw exactly the same pixels as before.
project acme/text-only-preview
# PDFs need a renderer, which preview.sh doesn't start: docspring-dev's newest renderer image, on this preview's app.
# preview.sh's stop leaves it, so it's replaced here; `docker rm -f vci-preview-text-only-renderer` removes it.
docker rm -f "vci-preview-$name-renderer" >/dev/null 2>&1 || true
restarting renderer -e "VISUALCI_API_URL=http://127.0.0.1:$app_port" -e VISUALCI_RENDERER_TOKEN=preview-renderer-token \
  -e "VISUALCI_RENDERER_VERSION=$(cat "$root/docker/renderer.version")" \
  "$(docker images visualci-renderer --format '{{.Repository}}:{{.Tag}}' | head -1)"
work=$1
mkdir -p "$work/a/scans" "$work/b/scans"
scan() {
  python3 -I - "$@" <<'PY'
import sys, zlib
path, ocr1, ocr2 = sys.argv[1], sys.argv[2], sys.argv[3]
w, h = 600, 200
# The "scan": a grey page with dark bars where its lines of print are
rows = bytearray()
for y in range(h):
    for x in range(w):
        ink = 30 <= y % 50 < 42 and 40 <= x < 560 and (x // 37) % 5 != 4
        rows += bytes([60 if ink else 238])
image = zlib.compress(bytes(rows), 9)
def page(n, ocr):
    # The scan drawn, then its OCR text over it in render mode 3: invisible, but searchable and extracted
    draw = b"q 500 0 0 167 56 %d cm /Scan Do Q " % (560 if n == 1 else 420)
    return draw + ocr.encode()
objs = []
def add(o):
    objs.append(o); return len(objs)
catalog = add(None); pages = add(None)
img = add(b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceGray /BitsPerComponent 8 "
          b"/Filter /FlateDecode /Length %d >>\nstream\n" % (w, h, len(image)) + image + b"\nendstream")
font = add(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>")
kids = []
for content in (page(1, ocr1), page(2, ocr2)):
    c = add(b"<< /Length %d >>\nstream\n" % len(content) + content + b"\nendstream")
    kids.append(add(b"<< /Type /Page /Parent %d 0 R /MediaBox [0 0 612 792] /Contents %d 0 R "
                    b"/Resources << /XObject << /Scan %d 0 R >> /Font << /F1 %d 0 R >> >> >>" % (pages, c, img, font)))
objs[catalog - 1] = b"<< /Type /Catalog /Pages %d 0 R >>" % pages
objs[pages - 1] = b"<< /Type /Pages /Kids [%s] /Count %d >>" % (b" ".join(b"%d 0 R" % k for k in kids), len(kids))
out = b"%PDF-1.4\n"; offs = []
for i, o in enumerate(objs, 1):
    offs.append(len(out)); out += b"%d 0 obj\n" % i + o + b"\nendobj\n"
x = len(out)
out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1) + b"".join(b"%010d 00000 n \n" % o for o in offs)
out += b"trailer\n<< /Size %d /Root %d 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, catalog, x)
open(path, "wb").write(out)
PY
}
ocr() { printf 'BT 3 Tr /F1 %s Tf %s Td (%s) Tj 0 -50 Td (%s) Tj ET' "$1" "$2" "$3" "$4"; }
# The first OCR run, and the second: page 1 read a digit differently, page 2 the same words at another size
scan "$work/a/scans/invoice-1042.pdf" "$(ocr 12 '64 690' 'Invoice 1042' 'Total 120.00')" \
  "$(ocr 12 '64 690' 'Thank you for your business' 'Payment due in 30 days')"
scan "$work/b/scans/invoice-1042.pdf" "$(ocr 12 '64 690' 'Invoice 1042' 'Total 128.00')" \
  "$(ocr 11 '65 691' 'Thank you for your business' 'Payment due in 30 days')"

first=$(send main a000001 "$work/a")
pr=$(send rescan-ocr b000002 "$work/b" 12)
pid=$(psql "$base/$db" -tAc "SELECT s.pid FROM snapshots s JOIN builds b ON b.id = s.build_id JOIN projects p \
  ON p.id = b.project_id WHERE p.slug = 'text-only-preview' AND b.number = $pr AND s.name LIKE 'scans/%' LIMIT 1")
echo "main #$first (first OCR run), pull request #$pr (OCR redone): page 1 'text changed', page 2 'same pixels'"
open_at "/acme/text-only-preview/builds/$pr/snapshots/$pid"
