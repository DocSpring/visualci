"""The Python guide's example apps (https://visualci.com/docs/gallery/python/), run offline: the contract's fleetlayer
fixture is the manifest, served by a local HTTP server. Each page must hold exactly the package's render() output,
the package's stylesheet and script, and the hydrate call; and a manifest that can't be read must fail the deploy
or the build.

They need Django, Flask, Jinja2 and MkDocs, the package's static files (bin/assets), and the package installed (MkDocs
finds its plugin by the package's entry point), so they aren't in tests/:

    bin/assets   # after `pnpm build` in clients/gallery
    python3 -m venv /tmp/gallery-examples
    /tmp/gallery-examples/bin/pip install -r examples/requirements.txt -e .
    PYTHONPATH=src /tmp/gallery-examples/bin/python -W error -m unittest discover -s examples/tests
"""

from __future__ import annotations

import http.server
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

import visualci_gallery

EXAMPLES = Path(__file__).resolve().parents[1]
PACKAGE = EXAMPLES.parent
FIXTURE = PACKAGE.parent / "contract" / "fixtures" / "fleetlayer"
MANIFEST = json.loads((FIXTURE / "manifest.json").read_text(encoding="utf-8"))
GOLDEN = (FIXTURE / "gallery.html").read_text(encoding="utf-8")
STATIC = Path(visualci_gallery.static_dir()) / "visualci_gallery"
HYDRATE = 'document.querySelectorAll("[data-vg]").forEach(function (el) { VisualCIGallery.hydrate(el); });'

# The examples' manifest URLs point here; /empty.json has nothing to show and /down.json answers 503.
ROUTES = {
    "/g/acme/web/gallery.json": (200, json.dumps(MANIFEST).encode()),
    "/empty.json": (200, b'{"groups": []}'),
    "/down.json": (503, b""),
}
server: http.server.HTTPServer


def url(path: str) -> str:
    return f"http://127.0.0.1:{server.server_port}{path}"


def setUpModule():
    global server
    missing = [name for name in ("visualci_gallery.js", "visualci_gallery.css") if not (STATIC / name).is_file()]
    if missing:
        raise RuntimeError(f"{STATIC} has no {', '.join(missing)}: run bin/assets (after pnpm build in clients/gallery)")

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            status, body = ROUTES.get(self.path, (404, b""))
            self.send_response(status)
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    server = http.server.HTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()


def tearDownModule():
    server.shutdown()
    server.server_close()


def load(name: str, path: Path):
    """An example's module by its path, under a name of its own."""
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


class Page:
    def assert_page(self, html: str, gallery: str, css: str, js: str):
        """The page holds the gallery's markup unescaped, the stylesheet before it, then the script and the hydrate
        call after it."""
        self.assertIn(gallery, html)
        self.assertLess(html.index(f'<link rel="stylesheet" href="{css}">'), html.index(gallery))
        self.assertLess(html.index(gallery), html.index(f'<script src="{js}"></script>'))
        self.assertLess(html.index(f'<script src="{js}"></script>'), html.index(HYDRATE))


class DjangoExample(Page, unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(EXAMPLES / "django"))
        os.environ["DJANGO_SETTINGS_MODULE"] = "mysite.settings"
        import django
        from django.test.utils import setup_test_environment

        django.setup()
        setup_test_environment()
        from screenshots import views

        cls.views = views

    def settings(self, manifest: str):
        from django.test import override_settings

        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.file = Path(tmp.name) / "gallery.json"
        return override_settings(VISUALCI_GALLERY_URL=url(manifest), VISUALCI_GALLERY_FILE=self.file, STATIC_ROOT=Path(tmp.name) / "static")

    def test_screenshots_page(self):
        from django.contrib.staticfiles import finders
        from django.core.management import call_command
        from django.test import Client

        self.assertEqual(GOLDEN, visualci_gallery.render(MANIFEST, **self.views.GALLERY_OPTIONS))
        with self.settings("/g/acme/web/gallery.json"):
            call_command("fetch_gallery")
            self.assertEqual(MANIFEST, json.loads(self.file.read_text(encoding="utf-8")))
            response = Client().get("/screenshots/")
            self.assertEqual(200, response.status_code)
            self.assert_page(
                response.content.decode(),
                GOLDEN,
                "/static/visualci_gallery/visualci_gallery.css",
                "/static/visualci_gallery/visualci_gallery.js",
            )
            # staticfiles finds the package's files, and collectstatic copies them.
            self.assertEqual(STATIC / "visualci_gallery.js", Path(finders.find("visualci_gallery/visualci_gallery.js")))
            call_command("collectstatic", interactive=False, verbosity=0)
            from django.conf import settings

            for name in ("visualci_gallery.js", "visualci_gallery.css"):
                collected = Path(settings.STATIC_ROOT) / "visualci_gallery" / name
                self.assertEqual((STATIC / name).read_bytes(), collected.read_bytes())

    def test_fetch_fails_the_deploy(self):
        from django.core.management import CommandError, call_command

        for manifest, message in [("/down.json", "couldn't read .*/down.json: HTTP 503"), ("/empty.json", "no screenshots")]:
            with self.subTest(manifest=manifest), self.settings(manifest), mock.patch("visualci_gallery.time.sleep"):
                with self.assertRaisesRegex(CommandError, message):
                    call_command("fetch_gallery")
                self.assertFalse(self.file.exists())


class FlaskExample(Page, unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.module = load("flask_example", EXAMPLES / "flask" / "app.py")
        cls.app = cls.module.app

    def configure(self, manifest: str):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.file = Path(tmp.name) / "gallery.json"
        saved = dict(self.app.config)
        self.addCleanup(lambda: (self.app.config.clear(), self.app.config.update(saved)))
        self.app.config.update(VISUALCI_GALLERY_URL=url(manifest), VISUALCI_GALLERY_FILE=self.file)

    def get(self, client, path: str):
        response = client.get(path)
        try:
            self.assertEqual(200, response.status_code, path)
            return response.data
        finally:
            response.close()

    def test_pages(self):
        self.configure("/g/acme/web/gallery.json")
        result = self.app.test_cli_runner().invoke(args=["fetch-gallery"])
        self.assertEqual(0, result.exit_code, result.output)
        self.assertEqual(MANIFEST, json.loads(self.file.read_text(encoding="utf-8")))

        css = "/gallery/visualci_gallery/visualci_gallery.css"
        js = "/gallery/visualci_gallery/visualci_gallery.js"
        self.assertEqual(GOLDEN, visualci_gallery.render(MANIFEST, **self.module.SCREENSHOTS))
        band = visualci_gallery.render(MANIFEST, **self.module.BAND)
        self.assertIn('data-vg-layout="strip"', band)
        self.assertIn('<a href="/screenshots/">See all screenshots</a>', band)
        with self.app.test_client() as client:
            self.assert_page(self.get(client, "/screenshots/").decode(), GOLDEN, css, js)
            home = self.get(client, "/").decode()
            self.assert_page(home, band, css, js)
            self.assertIn('<link rel="stylesheet" href="/static/site.css">', home)
            # The package's files, served by the blueprint.
            self.assertEqual((STATIC / "visualci_gallery.js").read_bytes(), self.get(client, js))
            self.assertEqual((STATIC / "visualci_gallery.css").read_bytes(), self.get(client, css))

    def test_fetch_fails_the_deploy(self):
        for manifest, message in [("/down.json", "couldn't read .*/down.json: HTTP 503"), ("/empty.json", "no screenshots")]:
            with self.subTest(manifest=manifest), mock.patch("visualci_gallery.time.sleep"):
                self.configure(manifest)
                result = self.app.test_cli_runner().invoke(args=["fetch-gallery"])
                self.assertEqual(1, result.exit_code)
                self.assertRegex(result.output, f"Error: .*{message}")
                self.assertFalse(self.file.exists())


class JinjaExample(Page, unittest.TestCase):
    """build.py, run as a site's build would run it."""

    def build(self, manifest: str):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        out = Path(tmp.name) / "site"
        # The package this test imported, wherever it's from (src/ or installed).
        package = str(Path(visualci_gallery.__file__).resolve().parents[1])
        env = {**os.environ, "PYTHONPATH": os.pathsep.join(filter(None, [package, os.environ.get("PYTHONPATH")]))}
        script = EXAMPLES / "jinja" / "build.py"
        run = subprocess.run(
            [sys.executable, "-W", "error", str(script), "--manifest", url(manifest), "--out", str(out)],
            capture_output=True, text=True, env=env, timeout=60,
        )
        return run, out

    def test_builds_the_site(self):
        run, out = self.build("/g/acme/web/gallery.json")
        self.assertEqual(0, run.returncode, run.stderr)
        options = load("jinja_example", EXAMPLES / "jinja" / "build.py").GALLERY_OPTIONS
        gallery = visualci_gallery.render(MANIFEST, **options)
        self.assertIn('data-vg-theme-source="page"', gallery)
        self.assert_page(
            (out / "index.html").read_text(encoding="utf-8"),
            gallery,
            "visualci_gallery/visualci_gallery.css",
            "visualci_gallery/visualci_gallery.js",
        )
        for name in ("visualci_gallery.js", "visualci_gallery.css"):
            self.assertEqual((STATIC / name).read_bytes(), (out / "visualci_gallery" / name).read_bytes())

    def test_fails_the_build(self):
        # /down.json is tried 3 times, a second and then two apart.
        for manifest, message in [("/down.json", "couldn't read .*/down.json: HTTP 503"), ("/empty.json", "no screenshots")]:
            with self.subTest(manifest=manifest):
                run, out = self.build(manifest)
                self.assertEqual(1, run.returncode)
                self.assertRegex(run.stderr, f"^build failed: .*{message}")
                self.assertFalse(out.exists())


class MkDocsExample(unittest.TestCase):
    """examples/mkdocs, built with MkDocs and Material as `mkdocs build` builds it, the manifest URL in each page sent
    to the local server."""

    SITE = EXAMPLES / "mkdocs"

    def build(self, manifest: str = "/g/acme/web/gallery.json", docs: Path | None = None) -> Path:
        from mkdocs.commands.build import build
        from mkdocs.config import load_config

        from visualci_gallery import mkdocs_plugin

        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        out = Path(tmp.name) / "site"
        real = mkdocs_plugin.fetch
        local = lambda u, **kw: real(u.replace("https://app.visualci.com/g/acme/web/gallery.json", url(manifest)), **kw)
        overrides = {"site_dir": str(out)}
        if docs is not None:
            overrides["docs_dir"] = str(docs)
        with mock.patch.object(mkdocs_plugin, "fetch", local), mock.patch("visualci_gallery.time.sleep"):
            build(load_config(str(self.SITE / "mkdocs.yml"), **overrides))
        return out

    def page(self, out: Path, path: str) -> str:
        return (out / path / "index.html").read_text(encoding="utf-8")

    def test_builds_the_site(self):
        out = self.build()
        # Each block, rendered with its options in place of the fence, as it is (no <p> or escaping around it).
        pages = {
            "screenshots": {"title": None, "screens": {"overview": {"title": "Overview", "caption": "Everything at a glance."}}, "order": ["overview"]},
            "tour": {
                "title": "See it in action",
                "heading_level": 2,
                "screens": {
                    "overview": {"title": "Overview", "caption": "What needs you, at a glance."},
                    "ios/sessions": {"title": "Sessions", "caption": "Every session on every machine."},
                },
                "order": ["overview", "access"],
                "groups": {"Mac approver": {"title": "On the Mac", "fit": "contain"}},
                "group_order": ["iPhone", "Web"],
            },
            "app": {"title": None, "theme_switch": False},
            "": {"layout": "strip", "title": None, "credit": False, "see_all": {"href": "screenshots/"}},
        }
        for path, options in pages.items():
            with self.subTest(page=path or "index"):
                html = self.page(out, path)
                gallery = visualci_gallery.render(MANIFEST, **options).rstrip("\n")
                self.assertIn(gallery, html)
                self.assertNotIn("visualci-gallery\nmanifest", html)
                prefix = "../" if path else ""
                css = f'<link rel="stylesheet" href="{prefix}assets/visualci_gallery/visualci_gallery.css">'
                self.assertLess(html.index(css), html.index(gallery))
                # Material's sizes come after the library's stylesheet, so they win.
                material = f'<link rel="stylesheet" href="{prefix}assets/visualci_gallery/material.css">'
                self.assertLess(html.index(css), html.index(material))
                lib = html.index(f'<script src="{prefix}assets/visualci_gallery/visualci_gallery.js"></script>')
                self.assertLess(lib, html.index(f'<script src="{prefix}assets/visualci_gallery/init.js"></script>'))
        # The screenshot block: one screenshot's HTML in place of the fence.
        shot = visualci_gallery.screenshot(MANIFEST, screen="overview", link=True).rstrip("\n")
        self.assertIn(shot, self.page(out, "overview"))
        self.assertNotIn("visualci-screenshot\nmanifest", self.page(out, "overview"))
        for name in ("visualci_gallery.js", "visualci_gallery.css"):
            self.assertEqual((STATIC / name).read_bytes(), (out / "assets/visualci_gallery" / name).read_bytes())
        material = (out / "assets/visualci_gallery/material.css").read_text(encoding="utf-8")
        self.assertIn(".md-typeset .vg {", material)
        self.assertIn("--vg-phone-card-min: 7.6rem;", material)
        init = (out / "assets/visualci_gallery/init.js").read_text(encoding="utf-8")
        self.assertIn("VisualCIGallery.hydrate(el)", init)
        self.assertIn("document$.subscribe", init)

    def assert_build_fails(self, message: str, **kwargs):
        """MkDocs logs the plugin's error and aborts the build."""
        from mkdocs.exceptions import Abort

        with self.assertLogs("mkdocs", level="ERROR") as logs, self.assertRaises(Abort):
            self.build(**kwargs)
        self.assertRegex("\n".join(logs.output), message)

    def test_fails_the_build(self):
        for manifest, message in [("/down.json", "couldn't read .*/down.json: HTTP 503"), ("/empty.json", "no screenshots")]:
            with self.subTest(manifest=manifest):
                self.assert_build_fails(f"visualci-gallery in index.md: .*{message}", manifest=manifest)

    def test_refuses_a_bad_block(self):
        for text, message in [
            ("title: x", "the block needs manifest: <the gallery manifest's URL>"),
            ("manifest: [", "the block isn't valid YAML"),
            ("manifest: https://app.visualci.com/g/acme/web/gallery.json\nlayout: carousel", "gallery option layout is invalid"),
            ("manifest: https://app.visualci.com/g/acme/web/gallery.json\nheadingLevel: 3", "unexpected keyword argument 'headingLevel'"),
                ]:
            with self.subTest(text=text):
                tmp = tempfile.TemporaryDirectory()
                self.addCleanup(tmp.cleanup)
                docs = Path(tmp.name)
                for name in ("index.md", "screenshots.md", "tour.md", "app.md", "overview.md"):
                    (docs / name).write_text("# Page\n", encoding="utf-8")
                (docs / "tour.md").write_text(f"# Tour\n\n```visualci-gallery\n{text}\n```\n", encoding="utf-8")
                self.assert_build_fails(f"visualci-gallery in tour.md: .*{re.escape(message)}", docs=docs)

    def test_refuses_a_bad_screenshot_block(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        docs = Path(tmp.name)
        for name in ("index.md", "screenshots.md", "app.md", "overview.md"):
            (docs / name).write_text("# Page\n", encoding="utf-8")
        (docs / "tour.md").write_text(
            "# Tour\n\n```visualci-screenshot\nmanifest: https://app.visualci.com/g/acme/web/gallery.json\nscreen: pricing\n```\n",
            encoding="utf-8",
        )
        self.assert_build_fails("visualci-screenshot in tour.md: .*the gallery manifest has no screen pricing", docs=docs)

    def test_pins_a_version(self):
        """A block's ref reads that version's manifest (`…/web@v2-0-0.json`); ref: null, the main one. A ref no version
        can have fails the build before anything is fetched."""
        from visualci_gallery import mkdocs_plugin

        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        docs = Path(tmp.name)
        for name in ("index.md", "screenshots.md", "app.md", "overview.md"):
            (docs / name).write_text("# Page\n", encoding="utf-8")
        block = lambda gid, ref: f"```visualci-gallery\nmanifest: https://app.visualci.com/g/acme/web/gallery.json\nid: {gid}\n{ref}\n```"
        (docs / "tour.md").write_text(f"# Tour\n\n{block('a', 'ref: v2.0.0')}\n\n{block('b', 'ref: null')}\n", encoding="utf-8")
        urls: list[str] = []

        def record(u: str, **kwargs):
            urls.append(u)
            return MANIFEST

        with mock.patch.object(mkdocs_plugin, "fetch", record):
            self.build(docs=docs)
            self.assertEqual(["https://app.visualci.com/g/acme/web/gallery@v2-0-0.json", url("/g/acme/web/gallery.json")], sorted(urls, reverse=True))
            (docs / "tour.md").write_text(f"# Tour\n\n{block('a', 'ref: latest')}\n", encoding="utf-8")
            urls.clear()
            self.assert_build_fails("visualci-gallery in tour.md: .*gallery option ref is invalid", docs=docs)
            self.assertEqual([], urls)

    def test_blocks_inside_other_code_blocks_stay_code(self):
        from visualci_gallery.mkdocs_plugin import fenced_blocks

        text = (
            "````md\n```visualci-gallery\nmanifest: x\n```\n````\n\n~~~visualci-gallery\nmanifest: y\n~~~\n\n"
            "```visualci-screenshot\nmanifest: z\n```\n"
        )
        self.assertEqual(
            [(6, 9, "", "manifest: y", "visualci-gallery"), (10, 13, "", "manifest: z", "visualci-screenshot")],
            list(fenced_blocks(text)),
        )

    def test_indented_blocks_and_raw_html(self):
        """A block in an admonition, in a list item, and inside raw HTML: each becomes the gallery, and no
        token is left in the page."""
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        docs = Path(tmp.name)
        for name in ("index.md", "screenshots.md", "app.md", "overview.md"):
            (docs / name).write_text("# Page\n", encoding="utf-8")
        block = lambda gid, pad: "\n".join(
            pad + line for line in ["```visualci-gallery", "manifest: https://app.visualci.com/g/acme/web/gallery.json", f"id: {gid}", "title: null", "```"]
        )
        (docs / "tour.md").write_text(
            f"# Tour\n\n!!! note\n\n{block('a', '    ')}\n\n- one\n\n{block('b', '  ')}\n\n- two\n\n"
            f'<div class="x">\n\n{block("c", "")}\n\n</div>\n',
            encoding="utf-8",
        )
        html = self.page(self.build(docs=docs), "tour")
        self.assertNotIn("VISUALCIGALLERY", html)
        self.assertNotIn("language-visualci-gallery", html)
        self.assertNotIn("<pre", html)
        self.assertIn('<div class="admonition note">', html)
        for gid in ("a", "b", "c"):
            with self.subTest(id=gid):
                self.assertIn(visualci_gallery.render(MANIFEST, id=gid, title=None).rstrip("\n"), html)


if __name__ == "__main__":
    unittest.main()
