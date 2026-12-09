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
- zero_pages.pdf: a page tree with no pages (/Count 0), as FOP writes for a document whose only content is an external
  document it couldn't include. It fails, as permanent, saying the PDF has no pages, rather than being drawn again.

- nested_forms.pdf: 8 levels of 8 shared form XObjects, each form drawing every form of the level below, as OpenPDF's
  nested form XObject stress test does: 8^8 draws from an 18 KB file (sc-10424). Drawn up to the renderer's form budget,
  with a warning, instead of running into its timeout.

- text_lines.pdf: two lines of text in Helvetica, a date and time with an object's address, and a footer time, for
  the layouts pdf_text_patterns match (sc-10701). Draws cleanly; `--layout` gives both lines.

Encrypted PDFs (sc-10424), with the standard security handler's RC4 (revision 3, 128-bit), as many generators write:

- owner_password_only.pdf: an owner password and an empty user password, its page encrypted with the key the empty
  password gives. Opens without a password, as in any viewer, and draws.
- user_password.pdf: a user password (its /U is made up, so no password opens it). Reported as encrypted, with no
  pages and a warning.
- public_key.pdf: certificate encryption (/Adobe.PubSec), whose made-up recipient no key opens. Reported as encrypted.
"""

import hashlib
from pathlib import Path

HERE = Path(__file__).resolve().parent


def pdf(objects: list[bytes], trailer: bytes = b"") -> bytes:
    """A PDF from its objects (object n is objects[n-1]), with a correct xref table. Object 1 is the catalog; `trailer`
    adds entries to the trailer (/Encrypt, /ID)."""
    out = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for n, body in enumerate(objects, start=1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % n + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    for offset in offsets:
        out += b"%010d 00000 n \n" % offset
    out += b"trailer\n<< /Size %d /Root 1 0 R %s>>\nstartxref\n%d\n%%%%EOF\n" % (len(objects) + 1, trailer, xref)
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


def zero_pages() -> bytes:
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [] /Count 0 >>",
    ])


# The standard security handler (ISO 32000-1, 7.6.3), revision 3 with a 128-bit RC4 key.
PAD = bytes.fromhex("28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a")
FILE_ID = bytes.fromhex("5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a")
PERMISSIONS = -4  # Every permission.


def rc4(key: bytes, data: bytes) -> bytes:
    s = list(range(256))
    j = 0
    for i in range(256):
        j = (j + s[i] + key[i % len(key)]) % 256
        s[i], s[j] = s[j], s[i]
    out, i, j = bytearray(), 0, 0
    for byte in data:
        i = (i + 1) % 256
        j = (j + s[i]) % 256
        s[i], s[j] = s[j], s[i]
        out.append(byte ^ s[(s[i] + s[j]) % 256])
    return bytes(out)


def padded(password: bytes) -> bytes:
    return (password + PAD)[:32]


def owner_entry(owner: bytes, user: bytes) -> bytes:
    """/O (algorithm 3)."""
    digest = hashlib.md5(padded(owner)).digest()
    for _ in range(50):
        digest = hashlib.md5(digest).digest()
    out = rc4(digest, padded(user))
    for i in range(1, 20):
        out = rc4(bytes(b ^ i for b in digest), out)
    return out


def file_key(user: bytes, o: bytes) -> bytes:
    """The document's key from a user password (algorithm 2)."""
    digest = hashlib.md5(padded(user) + o + PERMISSIONS.to_bytes(4, "little", signed=True) + FILE_ID).digest()
    for _ in range(50):
        digest = hashlib.md5(digest).digest()
    return digest


def user_entry(key: bytes) -> bytes:
    """/U (algorithm 5), its last 16 bytes arbitrary."""
    out = rc4(key, hashlib.md5(PAD + FILE_ID).digest())
    for i in range(1, 20):
        out = rc4(bytes(b ^ i for b in key), out)
    return out + bytes(16)


def object_key(key: bytes, number: int) -> bytes:
    """An object's key (algorithm 1), for generation 0."""
    return hashlib.md5(key + number.to_bytes(3, "little") + bytes(2)).digest()[:16]


def encrypt_dict(o: bytes, u: bytes) -> bytes:
    return b"<< /Filter /Standard /V 2 /R 3 /Length 128 /P %d /O <%s> /U <%s> >>" % (
        PERMISSIONS,
        o.hex().encode(),
        u.hex().encode(),
    )


ENCRYPTED_PAGE = b"0 0.5 0 rg 20 20 160 160 re f"


def owner_password_only() -> bytes:
    o = owner_entry(b"owner-secret", b"")
    key = file_key(b"", o)
    return pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
            stream(rc4(object_key(key, 4), ENCRYPTED_PAGE)),
            encrypt_dict(o, user_entry(key)),
        ],
        b"/Encrypt 5 0 R /ID [<%s> <%s>] " % (FILE_ID.hex().encode(), FILE_ID.hex().encode()),
    )


def user_password() -> bytes:
    o = owner_entry(b"owner-secret", b"user-secret")
    # A /U the empty password doesn't match: the check fails before any object is decrypted.
    u = hashlib.md5(b"synthetic user password").digest() * 2
    return pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
            stream(rc4(hashlib.md5(b"no key opens this").digest(), ENCRYPTED_PAGE)),
            encrypt_dict(o, u),
        ],
        b"/Encrypt 5 0 R /ID [<%s> <%s>] " % (FILE_ID.hex().encode(), FILE_ID.hex().encode()),
    )


def public_key() -> bytes:
    recipient = hashlib.sha256(b"synthetic recipient").hexdigest().encode() * 4
    return pdf(
        [
            b"<< /Type /Catalog /Pages 2 0 R >>",
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
            stream(rc4(hashlib.md5(b"no key opens this").digest(), ENCRYPTED_PAGE)),
            b"<< /Filter /Adobe.PubSec /SubFilter /adbe.pkcs7.s4 /V 2 /Length 128 /Recipients [<%s>] >>" % recipient,
        ],
        b"/Encrypt 5 0 R /ID [<%s> <%s>] " % (FILE_ID.hex().encode(), FILE_ID.hex().encode()),
    )


def nested_forms(levels: int = 8, fanout: int = 8) -> bytes:
    first = 5  # objects 1-4: catalog, pages, page, its content; then each level's forms, the leaves first

    def number(level: int, index: int) -> int:
        return first + level * fanout + index

    def names(level: int) -> bytes:
        return b" ".join(b"/X%d %d 0 R" % (i, number(level, i)) for i in range(fanout))

    draws = b" ".join(b"/X%d Do" % i for i in range(fanout))
    forms = []
    for level in range(levels):
        if level == 0:
            body, resources = b"0 0 1 RG 0 0 10 10 re S", b""
        else:
            body, resources = draws, b"/Resources << /XObject << %s >> >> " % names(level - 1)
        forms += [stream(body, b"/Type /XObject /Subtype /Form /BBox [0 0 20 20] " + resources)] * fanout
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R "
        b"/Resources << /XObject << %s >> >> >>" % names(levels - 1),
        stream(b"0 1 0 rg 120 120 60 60 re f q 1 0 0 1 50 50 cm " + draws + b" Q"),
        *forms,
    ])


def text_lines() -> bytes:
    return pdf([
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
        stream(b"BT /F1 12 Tf 72 720 Td (Generated 2026-12-07 at 0x7f3a2b) Tj ET "
               b"BT /F1 10 Tf 72 100 Td (Page footer 12:34) Tj ET"),
        HELV,
    ])


FIXTURES = {
    "annots_indirect_array.pdf": annots_indirect_array,
    "form_field_kids.pdf": form_field_kids,
    "da_missing_font.pdf": da_missing_font,
    "page_2_fails.pdf": page_2_fails,
    "no_page_draws.pdf": no_page_draws,
    "zero_pages.pdf": zero_pages,
    "nested_forms.pdf": nested_forms,
    "owner_password_only.pdf": owner_password_only,
    "user_password.pdf": user_password,
    "public_key.pdf": public_key,
    "text_lines.pdf": text_lines,
}

if __name__ == "__main__":
    for name, make in FIXTURES.items():
        (HERE / name).write_bytes(make())
        print(f"wrote {name}")
