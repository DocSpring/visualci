"""The gallery contract's golden fixtures (../contract): every fixture's manifest and options give exactly its
model.json and gallery.html, and every manifest in errors/ and option in option-errors/ is refused."""

from __future__ import annotations

import http.server
import json
import threading
import unittest
from pathlib import Path

from visualci_gallery import GalleryError, build_model, fetch, humanize, parse_shot, render, slugify

CONTRACT = Path(__file__).resolve().parents[2] / "contract"
OPTION_NAMES = {"headingLevel": "heading_level", "groupOrder": "group_order", "themeSwitch": "theme_switch", "seeAll": "see_all"}


def read(path: Path):
    return json.loads(path.read_text(encoding="utf-8"))


def options(raw: dict) -> dict:
    return {OPTION_NAMES.get(k, k): v for k, v in raw.items()}


class Contract(unittest.TestCase):
    def test_fixtures(self):
        dirs = sorted(p for p in (CONTRACT / "fixtures").iterdir() if p.is_dir())
        self.assertTrue(dirs)
        for d in dirs:
            with self.subTest(fixture=d.name):
                manifest = read(d / "manifest.json")
                opts = options(read(d / "options.json"))
                self.assertEqual(read(d / "model.json"), build_model(manifest, **opts))
                self.assertEqual((d / "gallery.html").read_text(encoding="utf-8"), render(manifest, **opts))

    def assert_refused(self, path: Path, run):
        """A refusal's message, word for word: <name>.message beside <name>.json."""
        with self.assertRaises(GalleryError) as e:
            run()
        self.assertEqual(path.with_suffix(".message").read_text(encoding="utf-8"), f"{e.exception}\n")

    def test_refuses_manifests(self):
        for path in sorted((CONTRACT / "errors").glob("*.json")):
            with self.subTest(error=path.name):
                self.assert_refused(path, lambda: render(read(path)))

    def test_refuses_options(self):
        manifest = read(CONTRACT / "fixtures" / "visualci" / "manifest.json")
        for path in sorted((CONTRACT / "option-errors").glob("*.json")):
            with self.subTest(error=path.name):
                self.assert_refused(path, lambda: render(manifest, **options(read(path))))


class Helpers(unittest.TestCase):
    def test_parse_shot(self):
        self.assertEqual("screenshots/app/billing", parse_shot("screenshots/app/billing/1440-dark-2x", 2880, 1800)["key"])
        self.assertEqual("phone", parse_shot("ios/usage-light", 1206, 2622)["size"])
        self.assertEqual("desktop", parse_shot("mac/proposal-light", 920, 992, "desktop")["size"])
        # A newline isn't the end of the string, and only ASCII digits are a width.
        self.assertIsNone(parse_shot("a-light-1440\n", 1440, 900)["theme"])
        self.assertIsNone(parse_shot("x/١٤٤٠-light", 1440, 900)["css_width"])

    def test_humanize_and_slugify(self):
        self.assertEqual("Billing, free plan", humanize(["billing", "free_plan"]))
        self.assertEqual("X", humanize(["--x--"]))
        self.assertEqual("SSig", humanize(["ßig"]))
        self.assertEqual("mac-approver", slugify("Mac approver"))
        self.assertEqual("os", slugify("İOS"))
        self.assertEqual("group", slugify("---"))

    def test_json_integers_and_bools(self):
        item = {"name": "a", "url": "https://x/a.png", "width": 1440.0, "height": 900.0}
        self.assertEqual(1440, build_model({"groups": [{"name": "G", "items": [item]}]})["groups"][0]["screens"][0]["variants"][0]["width"])
        with self.assertRaises(GalleryError):
            build_model({"groups": [{"name": "G", "items": [{**item, "width": True}]}]})
        with self.assertRaisesRegex(GalleryError, "headingLevel"):
            build_model({"groups": [{"name": "G", "items": [item]}]}, heading_level=True)
        with self.assertRaisesRegex(GalleryError, "bytes"):
            build_model({"groups": [{"name": "G", "items": [{**item, "bytes": True}]}]})
        with self.assertRaisesRegex(GalleryError, "preload"):
            build_model({"groups": [{"name": "G", "items": [item]}]}, preload={"count": True})
        model = build_model({"groups": [{"name": "G", "items": [{**item, "bytes": 2000.0}]}]}, preload={"count": 10.0})
        self.assertEqual(2000, model["groups"][0]["screens"][0]["variants"][0]["bytes"])
        self.assertEqual({"fold": 250, "count": 10, "bytes": 50_000_000, "parallel": 4}, model["preload"])


class Fetch(unittest.TestCase):
    def serve(self, status: int, body: bytes):
        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                self.send_response(status)
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return f"http://127.0.0.1:{server.server_port}/g/acme/web.json"

    def test_reads_the_manifest(self):
        url = self.serve(200, b'{"groups": []}')
        self.assertEqual({"groups": []}, fetch(url, attempts=1))

    def test_raises_naming_the_url(self):
        url = self.serve(503, b"")
        with self.assertRaises(GalleryError) as e:
            fetch(url, attempts=1)
        self.assertEqual(f"The screenshots gallery couldn't read {url}: HTTP 503", str(e.exception))

    def test_raises_on_bad_json(self):
        url = self.serve(200, b"<html>")
        with self.assertRaises(GalleryError):
            fetch(url, attempts=1)


if __name__ == "__main__":
    unittest.main()
