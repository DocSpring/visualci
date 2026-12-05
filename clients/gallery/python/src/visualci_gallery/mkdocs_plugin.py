"""The MkDocs plugin: a ```visualci-gallery fenced block in any page becomes the gallery, rendered when the site builds.

    # mkdocs.yml
    plugins:
      - search
      - visualci-gallery

    ```visualci-gallery
    manifest: https://app.visualci.com/g/acme/web.json
    title: null
    screens:
      overview: {title: Overview, caption: Everything at a glance.}
    ```

The block is YAML: `manifest`, then the gallery's options in the package's spelling (heading_level, group_order,
theme_switch, see_all, ...), passed to render() as they are. Each manifest is read once a build. A manifest that can't
be read, or has nothing to show, and invalid options, fail the build, naming the page. The plugin adds the library's
stylesheet and script to every page, and a small script that hydrates each gallery, again after Material's instant
navigation. With theme_switch: false a gallery follows the theme's light and dark toggle (Material's palette toggle,
the mkdocs theme's color mode).

Plugin options: `timeout` (seconds for each try, default 20) and `attempts` (default 3).
"""

from __future__ import annotations

import re
import secrets
from typing import Any

import yaml
from mkdocs.config import config_options
from mkdocs.config.base import Config
from mkdocs.exceptions import PluginError
from mkdocs.plugins import BasePlugin
from mkdocs.structure.files import File, Files

from . import GalleryError, fetch, render, static_dir

ASSETS = "assets/visualci_gallery"
FENCE = re.compile(r"^( {0,3})(`{3,}|~{3,})\s*([^\s`]*)[^`]*$")

# Hydrates every gallery on the page, on load and after each instant navigation (Material's document$), and lets the
# galleries of a page that's gone go. <html data-theme> follows the theme's own dark mode so that a gallery with
# theme_switch: false follows it: Material marks it on <body data-md-color-scheme> ("slate" is dark), the mkdocs theme
# on <html data-bs-theme>.
INIT_JS = """(function () {
  var live = [];
  function hydrateAll() {
    live = live.filter(function (g) {
      if (document.contains(g.root)) return true;
      g.destroy();
      return false;
    });
    document.querySelectorAll("[data-vg]").forEach(function (el) {
      var g = VisualCIGallery.hydrate(el);
      if (live.indexOf(g) === -1) live.push(g);
    });
  }
  function syncTheme() {
    var html = document.documentElement;
    var md = document.body && document.body.getAttribute("data-md-color-scheme");
    var bs = html.getAttribute("data-bs-theme");
    var theme = md ? (md === "slate" ? "dark" : "light") : bs === "dark" || bs === "light" ? bs : null;
    if (theme && html.getAttribute("data-theme") !== theme) html.setAttribute("data-theme", theme);
  }
  function start() {
    syncTheme();
    var watch = { attributes: true, attributeFilter: ["data-md-color-scheme", "data-bs-theme"] };
    new MutationObserver(syncTheme).observe(document.documentElement, watch);
    if (document.body) new MutationObserver(syncTheme).observe(document.body, watch);
    if (window.document$ && window.document$.subscribe) window.document$.subscribe(hydrateAll);
    else hydrateAll();
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
  else start();
})();
"""


class GalleryConfig(Config):
    timeout = config_options.Type((int, float), default=20)
    attempts = config_options.Type(int, default=3)


def gallery_blocks(markdown: str):
    """Each ```visualci-gallery block outside other code blocks: (start line, end line after it, its YAML text)."""
    lines = markdown.split("\n")
    i = 0
    while i < len(lines):
        m = FENCE.match(lines[i])
        if not m:
            i += 1
            continue
        fence, info = m.group(2), m.group(3)
        closing = re.compile(rf"^ {{0,3}}{re.escape(fence[0])}{{{len(fence)},}}\s*$")
        end = i + 1
        while end < len(lines) and not closing.match(lines[end]):
            end += 1
        if info == "visualci-gallery":
            yield i, min(end + 1, len(lines)), "\n".join(lines[i + 1 : end])
        i = end + 1


class GalleryPlugin(BasePlugin[GalleryConfig]):
    def __init__(self) -> None:
        self._manifests: dict[str, Any] = {}
        self._html: dict[str, str] = {}

    def on_config(self, config, **kwargs):
        config.extra_css.append(f"{ASSETS}/visualci_gallery.css")
        config.extra_javascript.append(f"{ASSETS}/visualci_gallery.js")
        config.extra_javascript.append(f"{ASSETS}/init.js")
        return config

    def on_pre_build(self, config, **kwargs):
        self._manifests.clear()
        self._html.clear()

    def on_files(self, files: Files, config, **kwargs):
        static = static_dir() / "visualci_gallery"
        for name in ("visualci_gallery.js", "visualci_gallery.css"):
            files.append(File.generated(config, f"{ASSETS}/{name}", abs_src_path=str(static / name)))
        files.append(File.generated(config, f"{ASSETS}/init.js", content=INIT_JS))
        return files

    def _manifest(self, url: str) -> Any:
        if url not in self._manifests:
            self._manifests[url] = fetch(url, timeout=self.config.timeout, attempts=self.config.attempts)
        return self._manifests[url]

    def on_page_markdown(self, markdown: str, page, **kwargs):
        blocks = list(gallery_blocks(markdown))
        if not blocks:
            return markdown
        lines = markdown.split("\n")
        where = page.file.src_uri
        for start, end, text in reversed(blocks):
            try:
                options = yaml.safe_load(text) or {}
                if not isinstance(options, dict) or not isinstance(options.get("manifest"), str):
                    raise GalleryError("the block needs manifest: <the gallery manifest's URL>")
                url = options.pop("manifest")
                html = render(self._manifest(url), **options)
            except yaml.YAMLError as e:
                raise PluginError(f"visualci-gallery in {where}: the block isn't valid YAML: {e}") from e
            except (GalleryError, TypeError) as e:
                raise PluginError(f"visualci-gallery in {where}: {e}") from e
            # A token Markdown leaves alone, swapped for the HTML once the page is HTML (on_page_content).
            token = f"VISUALCIGALLERY{secrets.token_hex(8)}"
            self._html[token] = html
            lines[start:end] = ["", token, ""]
        return "\n".join(lines)

    def on_page_content(self, html: str, page, **kwargs):
        for token in [t for t in self._html if t in html]:
            html = html.replace(f"<p>{token}</p>", self._html.pop(token).rstrip("\n"))
        return html
