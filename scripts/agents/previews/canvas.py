# The preview scripts' drawing helpers, piped ahead of a script's own Python (`draw_py` in preview.sh): a blank
# picture, filled boxes on it, and writing it as a PNG.
import json, struct, sys, zlib

w = h = 0
px = []


def blank(width, height, background):
    global w, h, px
    w, h = width, height
    px = [[background] * w for _ in range(h)]


def box(x0, y0, x1, y1, c):
    for y in range(max(0, y0), min(h, y1)):
        for x in range(max(0, x0), min(w, x1)):
            px[y][x] = c


def save_png(path):
    rows = b"".join(b"\x00" + b"".join(bytes(c) for c in row) for row in px)
    def chunk(k, d):
        return struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d) & 0xFFFFFFFF)
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                          + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))
