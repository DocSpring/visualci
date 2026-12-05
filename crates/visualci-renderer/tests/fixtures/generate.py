#!/usr/bin/env python3
"""The renderer's synthetic fixtures: small PDFs written byte by byte, each with one structural quirk real form PDFs
have (sc-10019). Every value in them is made up. Run it from anywhere to write them next to this script; the output is
the same on every run, and scripts/ci/renderer-fixtures.sh says what each must draw.

- annots_indirect_array.pdf: a page whose /Annots is an indirect reference to an array of widget references, in a form
  that asks for its appearances to be refreshed (/NeedAppearances), every field with a usable /DA. Draws cleanly.
- form_field_kids.pdf: a field tree (a parent field whose kids are the widgets, a widget with its own /DA) in a form
  asking for a refresh. Draws cleanly.
- da_missing_font.pdf: a field whose /DA names a font the form's /DR doesn't have (`/Helvetica`, as many authoring
  tools write it), in blue at 14 pt. Drawn with the fallback font, keeping the size and colour, and a warning.
- page_2_fails.pdf: two pages; page 2 paints a shading of an unknown type (99). Page 1 draws, page 2 comes out blank
  with a warning, and the document keeps both pages.
- no_page_draws.pdf: one page, painting the same unknown shading. No page draws, so the render fails, as permanent,
  rather than passing as a blank document.
"""

from pathlib import Path

HERE = Path(__file__).resolve().parent


def pdf(objects: list[bytes]) -> bytes:
    """A PDF from its objects (object n is objects[n-1]), with a correct xref table. Object 1 is the catalog."""
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for n, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % n + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for offset in offsets:
        out += b"%010d 00000 n \n" % offset
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, xref)
    return bytes(out)


def stream(data: bytes, extra: bytes = b"") -> bytes:
    return b"<< /Length %d %s>>\nstream\n" % (len(data), extra) + data + b"\nendstream"


HELV = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
LABELS = stream(b"BT /F1 12 Tf 40 250 Td (Synthetic form: name) Tj 0 -60 Td (Synthetic form: city) Tj ET")


def annots_indirect_array() -> bytes:
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm 6 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R "
        b"/Resources << /Font << /F1 5 0 R >> >> /Annots 7 0 R >>",
        LABELS,
        HELV,
        b"<< /Fields [8 0 R 9 0 R] /NeedAppearances true /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 5 0 R >> >> >>",
        b"[8 0 R 9 0 R]",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (Ada Example) /Rect [40 210 260 235] /F 4 /P 3 0 R "
        b"/DA (/Helv 11 Tf 0 g) >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (city) /V (Sampletown) /Rect [40 150 260 175] /F 4 /P 3 0 R "
        b"/DA (/Helv 11 Tf 0 0 1 rg) >>",
    ])


def form_field_kids() -> bytes:
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm 6 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R "
        b"/Resources << /Font << /F1 5 0 R >> >> /Annots [8 0 R 9 0 R] >>",
        LABELS,
        HELV,
        b"<< /Fields [7 0 R] /NeedAppearances true /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 5 0 R >> >> >>",
        # A parent field holding the value; its two widgets show it.
        b"<< /FT /Tx /T (shared) /V (Same value twice) /DA (/Helv 10 Tf 0 g) /Kids [8 0 R 9 0 R] >>",
        b"<< /Type /Annot /Subtype /Widget /Parent 7 0 R /Rect [40 210 260 235] /F 4 /P 3 0 R >>",
        b"<< /Type /Annot /Subtype /Widget /Parent 7 0 R /Rect [40 150 260 175] /F 4 /P 3 0 R "
        b"/DA (/Helv 14 Tf 1 0 0 rg) >>",
    ])


def da_missing_font() -> bytes:
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm 6 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R "
        b"/Resources << /Font << /F1 5 0 R >> >> /Annots [7 0 R 8 0 R] >>",
        LABELS,
        HELV,
        b"<< /Fields [7 0 R 8 0 R] /NeedAppearances true /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 5 0 R >> >> >>",
        # /Helvetica isn't in /DR: PDFBox can't refresh this field.
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (name) /V (Ada Example) /Rect [40 210 260 235] /F 4 /P 3 0 R "
        b"/DA (/Helvetica 14 Tf 0 0 1 rg) >>",
        b"<< /Type /Annot /Subtype /Widget /FT /Tx /T (city) /V (Sampletown) /Rect [40 150 260 175] /F 4 /P 3 0 R "
        b"/DA (/Helv 11 Tf 0 g) >>",
    ])


def page_2_fails() -> bytes:
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        stream(b"0 0 1 rg 10 10 100 100 re f"),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Contents 6 0 R /Resources << /Shading << /S1 7 0 R >> >> >>",
        stream(b"/S1 sh"),
        b"<< /ShadingType 99 /ColorSpace /DeviceRGB >>",
    ])


def no_page_draws() -> bytes:
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /Contents 4 0 R /Resources << /Shading << /S1 5 0 R >> >> >>",
        stream(b"/S1 sh"),
        b"<< /ShadingType 99 /ColorSpace /DeviceRGB >>",
    ])


FIXTURES = {
    "annots_indirect_array.pdf": annots_indirect_array,
    "form_field_kids.pdf": form_field_kids,
    "da_missing_font.pdf": da_missing_font,
    "page_2_fails.pdf": page_2_fails,
    "no_page_draws.pdf": no_page_draws,
}

if __name__ == "__main__":
    for name, make in FIXTURES.items():
        (HERE / name).write_bytes(make())
        print(f"wrote {name}")
