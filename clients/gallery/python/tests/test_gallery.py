"""The gallery contract's golden fixtures (../contract): every fixture's manifest and options give exactly its
model.json and gallery.html, and every manifest in errors/ and option in option-errors/ is refused."""

from __future__ import annotations

import http.server
import json
import threading
import unittest
from pathlib import Path

from visualci_gallery import (
    GalleryError,
    build_model,
    fetch,
    humanize,
    manifest_url,
    options_json,
    parse_shot,
    render,
    screenshot,
    screenshot_markdown,
    slugify,
)

CONTRACT = Path(__file__).resolve().parents[2] / "contract"
OPTION_NAMES = {
    "headingLevel": "heading_level",
    "groupOrder": "group_order",
    "themeSwitch": "theme_switch",
    "seeAll": "see_all",
    "deepLinks": "deep_links",
    "transitionDuration": "transition_duration",
    "newBadges": "new_badges",
    "tabPaths": "tab_paths",
}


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

    def test_refs(self):
        """refs.json: the manifest a pinned version reads, or the refusal's message."""
        cases = read(CONTRACT / "refs.json")
        self.assertTrue(cases)
        for c in cases:
            with self.subTest(ref=c["ref"], manifest=c["manifest"]):
                if "error" in c:
                    with self.assertRaises(GalleryError) as e:
                        manifest_url(c["manifest"], c["ref"])
                    self.assertEqual(c["error"], str(e.exception))
                else:
                    self.assertEqual(c["url"], manifest_url(c["manifest"], c["ref"]))


class Screenshots(unittest.TestCase):
    """contract/screenshots: each case's exact HTML and Markdown, and each refusal's message. Options that aren't an
    object (options-*.json) can't be keyword arguments, so they don't apply here."""

    dir = CONTRACT / "screenshots"

    def test_cases(self):
        manifest = read(self.dir / "manifest.json")
        paths = sorted((self.dir / "cases").glob("*.json"))
        self.assertTrue(paths)
        for path in paths:
            with self.subTest(case=path.stem):
                opts = read(path)
                self.assertEqual(path.with_suffix(".html").read_text(encoding="utf-8"), screenshot(manifest, **opts))
                self.assertEqual(path.with_suffix(".md").read_text(encoding="utf-8"), screenshot_markdown(manifest, **opts))

    def test_refusals(self):
        manifest = read(self.dir / "manifest.json")
        for path in sorted((self.dir / "errors").glob("*.json")):
            opts = read(path)
            if not isinstance(opts, dict):
                continue
            with self.subTest(error=path.name):
                for run in (screenshot, screenshot_markdown):
                    with self.assertRaises(GalleryError) as e:
                        run(manifest, **opts)
                    self.assertEqual(path.with_suffix(".message").read_text(encoding="utf-8"), f"{e.exception}\n")

    def test_unknown_option(self):
        with self.assertRaises(TypeError):
            screenshot(read(self.dir / "manifest.json"), screen="overview", heading_level=2)

class Helpers(unittest.TestCase):
    def test_parse_shot(self):
        def shot(key, values, x2=False, css_width=None):
            return {"key": key, "values": values, "x2": x2, "css_width": css_width}

        cases = {
            "overview-dark-1440": shot("overview", {"theme": "dark"}, css_width=1440),
            "ios/usage-light.png": shot("ios/usage", {"theme": "light"}),
            "shots/app/billing/1440-dark-2x": shot("shots/app/billing", {"theme": "dark"}, True, 1440),
            "dark-mode-light": shot("dark-mode", {"theme": "light"}),
            # Values and the width in any order, and a size by name.
            "home-1440-light": shot("home", {"theme": "light"}, css_width=1440),
            "home-phone-dark": shot("home", {"theme": "dark", "size": "phone"}),
            "shots/home/phone-light": shot("shots/home", {"theme": "light", "size": "phone"}),
            # `<screen>/<width>`: a theme-less app's sizes pair by folder.
            "issues/1440": shot("issues", {}, css_width=1440),
            "issues/390-2x": shot("issues", {}, True, 390),
            # A width alone after other words, or a name that is only values, is a screen of its own.
            "overview-1440": shot("overview-1440", {}),
            "light": shot("light", {}),
            "1440-dark": shot("1440-dark", {}),
            "a-1440-2x": shot("a-1440-2x", {}),
            # Only ASCII digits are a width, and a newline isn't the end of the string.
            "x/\u0661\u0664\u0664\u0660-light": shot("x/\u0661\u0664\u0664\u0660", {"theme": "light"}),
            "a-light-1440\n": shot("a-light-1440\n", {}),
            "logo.PNG": shot("logo", {}),
            # Leading zeros don't count.
            "a-light-0390": shot("a", {"theme": "light"}, css_width=390),
        }
        for name, expected in cases.items():
            with self.subTest(name=name):
                self.assertEqual(expected, parse_shot(name))

    def test_parse_shot_peels_the_longest_value_once_per_dimension(self):
        item = {"name": "a", "url": "https://x/a", "width": 1, "height": 1}
        dims = build_model(
            {"groups": [{"name": "G", "items": [item]}]},
            dimensions=[
                {"key": "theme", "values": [{"key": "light"}, {"key": "dark"}, {"key": "high-contrast"}]},
                {"key": "lang", "values": [{"key": "en"}, {"key": "fr"}]},
            ],
        )["dimensions"]
        self.assertEqual(
            {"key": "pricing", "values": {"theme": "high-contrast", "lang": "fr"}, "x2": False, "css_width": None},
            parse_shot("pricing-high-contrast-fr", dims),
        )
        self.assertEqual(
            {"key": "dark", "values": {"theme": "light"}, "x2": False, "css_width": None}, parse_shot("dark-light", dims)
        )

    def test_refuses_a_screen_missing_a_theme(self):
        def item(name, width=1440, height=900):
            return {"name": name, "url": f"https://x/{name}.png", "width": width, "height": height}

        groups = [{"name": "G", "items": [item("a-light-1440"), item("a-dark-1440"), item("a-light-390", 390, 844)]}]
        with self.assertRaises(GalleryError) as e:
            build_model({"groups": groups})
        self.assertEqual("gallery screen a in group G has no dark phone screenshot", str(e.exception))

    def test_humanize_and_slugify(self):
        self.assertEqual("Billing, free plan", humanize(["billing", "free_plan"]))
        self.assertEqual("X", humanize(["--x--"]))
        self.assertEqual("SSig", humanize(["ßig"]))
        self.assertEqual("New session", humanize(["newSession"]))
        self.assertEqual("API keys", humanize(["APIKeys"]))
        self.assertEqual("iOS settings", humanize(["iOSSettings"]))
        self.assertEqual("Settings, profile", humanize(["Settings", "Profile"]))
        self.assertEqual("iPhone home", humanize(["iPhone-home"]))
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

    def test_search_and_new_badges_bools_are_not_numbers(self):
        manifest = {"groups": [{"name": "G", "items": [{"name": "a", "url": "https://x/a.png", "width": 10, "height": 10}]}]}
        # True means always (search) and 30 days (new_badges), never the number 1.
        self.assertTrue(build_model(manifest, search=True)["search"])
        self.assertFalse(build_model(manifest, search=2)["search"])
        self.assertTrue(build_model(manifest, search=1.0)["search"])
        self.assertTrue(build_model(manifest, search=0)["search"])
        self.assertFalse(build_model(manifest, search=False)["search"])
        self.assertFalse(build_model(manifest)["search"])
        self.assertFalse(build_model(manifest, search=True, layout="strip")["search"])
        self.assertEqual(30, build_model(manifest, new_badges=True)["newBadges"])
        self.assertIsNone(build_model(manifest, new_badges=False)["newBadges"])
        model = build_model(manifest, new_badges=7.0)
        self.assertEqual(7, model["newBadges"])
        self.assertIsInstance(model["newBadges"], int)
        with self.assertRaisesRegex(GalleryError, "zoom"):
            build_model(manifest, zoom=1)
        with self.assertRaisesRegex(GalleryError, "search"):
            build_model(manifest, search=1.5)


class Versions(unittest.TestCase):
    def test_options_json_is_canonical(self):
        # Whole floats (json.loads of 2.0) as integers; keys by code point, not UTF-16; only " \\ and controls escaped.
        self.assertEqual(
            '{"headingLevel":2,"screens":{"a":{"caption":"\\"/<>&\\\\\\b\\u001f\u00e9"},"\uff00":{},"\U0001f600":{}},'
            '"title":null,"versions":true}',
            options_json(
                {
                    "versions": True,
                    "title": None,
                    "zoom": None,
                    "unknown": 1,
                    "headingLevel": 2.0,
                    "screens": {"\U0001f600": {}, "\uff00": {}, "a": {"caption": '"/<>&\\\b\x1f\u00e9'}},
                }
            ),
        )

    def test_versions_only_in_the_grid_with_listed_versions(self):
        item = {"name": "a", "url": "https://x/a.png", "width": 10, "height": 10}
        listed = [{"key": "v1", "label": "v1", "manifest": "https://x/g/a/w/gallery@v1.json"}]
        manifest = {"groups": [{"name": "G", "items": [item]}], "versions": listed}
        self.assertIsNone(build_model(manifest)["versions"])
        self.assertIsNone(build_model(manifest, versions=True, layout="strip")["versions"])
        self.assertIsNone(build_model({**manifest, "versions": []}, versions=True)["versions"])
        model = build_model(manifest, versions=True, heading_level=3.0)["versions"]
        self.assertEqual("https://x/g/a/w/gallery.json", model["latest"])
        self.assertEqual('{"headingLevel":3,"versions":true}', model["options"])


class Fetch(unittest.TestCase):
    def serve(self, status: int, body: bytes):
        self.paths: list[str] = []
        paths = self.paths

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                paths.append(self.path)
                self.send_response(status)
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return f"http://127.0.0.1:{server.server_port}/g/acme/web/gallery.json"

    def test_reads_the_manifest(self):
        url = self.serve(200, b'{"groups": []}')
        self.assertEqual({"groups": []}, fetch(url, attempts=1))

    def test_raises_naming_the_url(self):
        url = self.serve(503, b"")
        with self.assertRaises(GalleryError) as e:
            fetch(url, attempts=1)
        self.assertEqual(f"The screenshots gallery couldn't read {url}: HTTP 503", str(e.exception))

    def test_reads_a_pinned_version(self):
        url = self.serve(200, b'{"groups": [1]}')
        self.assertEqual({"groups": [1]}, fetch(url, ref="v2.0.0", attempts=1))
        self.assertEqual(self.paths, ["/g/acme/web/gallery@v2-0-0.json"])

    def test_refuses_a_bad_ref_before_fetching(self):
        url = self.serve(200, b"{}")
        with self.assertRaises(GalleryError) as e:
            fetch(url, ref="latest", attempts=1)
        self.assertEqual("gallery option ref is invalid", str(e.exception))
        self.assertEqual(self.paths, [])

    def test_raises_on_bad_json(self):
        url = self.serve(200, b"<html>")
        with self.assertRaises(GalleryError):
            fetch(url, attempts=1)


if __name__ == "__main__":
    unittest.main()
