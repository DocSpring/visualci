"""The MkDocs plugin: a ```visualci-gallery fenced block in any page becomes the gallery, rendered when the site builds,
and a ```visualci-screenshot block one screenshot.

    # mkdocs.yml
    plugins:
      - search
      - visualci-gallery

    ```visualci-gallery
    manifest: https://app.visualci.com/g/acme/web/gallery.json
    title: null
    screens:
      overview: {title: Overview, caption: Everything at a glance.}
    ```

The block is YAML: `manifest`, then the gallery's options in the package's spelling (heading_level, group_order,
theme_switch, see_all, ...), passed to render() as they are. A block may be indented (in an admonition, a content
tab, a list item). Each manifest is read once a build. A manifest that can't be read, or has nothing to show, and
invalid options, fail the build, naming the page. The plugin adds the library's stylesheet and script to every page,
the gallery's sizes scaled to Material's text, and a small script that hydrates each gallery, again after Material's
instant navigation. With theme_switch: false a gallery follows Material's palette toggle.

A ```visualci-screenshot block is YAML too: `manifest`, then screenshot()'s options (screen, group, theme, size, alt,
link, thumb, loading, dimensions, groups): an <img>, or a <picture> that shows the dark shot to dark readers.

A block's `ref` (a version's label or key, such as v2.0.0) reads that version's manifest in place of the main one, for
a page that always shows that release; the plugin option `ref` does it for every block (versioned docs), and a block's
`ref: null` reads the main manifest again.

Plugin options: `timeout` (seconds for each try, default 20), `attempts` (default 3) and `ref` (default none).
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

from . import GalleryError, fetch, manifest_url, render, screenshot, static_dir

ASSETS = "assets/visualci_gallery"
FENCE = re.compile(r"^([ \t]*)(`{3,}|~{3,})\s*([^\s`]*)[^`]*$")

# Material sets the root font size to 125% (20 px) and its article text to 0.8rem, so the gallery's rem sizes come out
# a quarter too big there: a title larger than the page's h1, and phone cards too wide for two to fit on a phone. Under
# Material's article (.md-typeset) the sizes are scaled to its 16 px text. A site sets its own on `.md-typeset .vg`.
MATERIAL_CSS = """.md-typeset .vg {
  --vg-gap: 1.2rem;
  --vg-card-min: 17.6rem;
  --vg-phone-card-min: 7.6rem;
  --vg-title-size: 1.6rem;
  --vg-group-title-size: 1.2rem;
  --vg-card-title-size: 0.9rem;
  --vg-small: 0.7rem;
}
"""

# Hydrates every gallery on the page, on load and after each instant navigation (Material's document$), and lets the
# galleries of a page that's gone go. <html data-theme> follows Material's dark mode (it marks it on
# <body data-md-color-scheme>, "slate" being dark), so that a gallery with theme_switch: false follows its toggle.
INIT_JS = """(function () {
  var live = [];
  function hydrateAll() {
    live = live.filter(function (g) {
      if (document.contains(g.root)) return true;
      g.destroy();
      return false;
    });
    Array.prototype.forEach.call(document.querySelectorAll("[data-vg]"), function (el) {
      var g = VisualCIGallery.hydrate(el);
      if (live.indexOf(g) === -1) live.push(g);
    });
  }
  function syncTheme() {
    var html = document.documentElement;
    var md = document.body.getAttribute("data-md-color-scheme");
    var theme = md ? (md === "slate" ? "dark" : "light") : null;
    if (theme && html.getAttribute("data-theme") !== theme) html.setAttribute("data-theme", theme);
  }
  function start() {
    syncTheme();
    new MutationObserver(syncTheme).observe(document.body, { attributes: true, attributeFilter: ["data-md-color-scheme"] });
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
    ref = config_options.Optional(config_options.Type(str))


# A block's info string, and what turns its options into HTML.
KINDS = {"visualci-gallery": render, "visualci-screenshot": screenshot}


def fenced_blocks(markdown: str):
    """Each ```visualci-gallery or ```visualci-screenshot block outside other code blocks, at any indent (inside an
    admonition, a content tab or a list item): (start line, end line after it, its indent, its YAML text without that
    indent, its kind)."""
    lines = markdown.split("\n")
    i = 0
    while i < len(lines):
        m = FENCE.match(lines[i])
        if not m:
            i += 1
            continue
        indent, fence, info = m.group(1), m.group(2), m.group(3)
        closing = re.compile(rf"^[ \t]*{re.escape(fence[0])}{{{len(fence)},}}\s*$")
        end = i + 1
        while end < len(lines) and not closing.match(lines[end]):
            end += 1
        if info in KINDS:
            body = [line[len(indent) :] if line.startswith(indent) else line.lstrip() for line in lines[i + 1 : end]]
            yield i, min(end + 1, len(lines)), indent, "\n".join(body), info
        i = end + 1


class GalleryPlugin(BasePlugin[GalleryConfig]):
    def __init__(self) -> None:
        self._manifests: dict[str, Any] = {}
        self._html: dict[str, str] = {}
        self._pages: dict[str, list[str]] = {}

    def on_config(self, config, **kwargs):
        config.extra_css.append(f"{ASSETS}/visualci_gallery.css")
        config.extra_css.append(f"{ASSETS}/material.css")
        config.extra_javascript.append(f"{ASSETS}/visualci_gallery.js")
        config.extra_javascript.append(f"{ASSETS}/init.js")
        return config

    def on_pre_build(self, config, **kwargs):
        self._manifests.clear()
        self._html.clear()
        self._pages.clear()

    def on_files(self, files: Files, config, **kwargs):
        static = static_dir() / "visualci_gallery"
        for name in ("visualci_gallery.js", "visualci_gallery.css"):
            files.append(File.generated(config, f"{ASSETS}/{name}", abs_src_path=str(static / name)))
        files.append(File.generated(config, f"{ASSETS}/material.css", content=MATERIAL_CSS))
        files.append(File.generated(config, f"{ASSETS}/init.js", content=INIT_JS))
        return files

    def _manifest(self, url: str, ref: Any) -> Any:
        url = manifest_url(url, ref)
        if url not in self._manifests:
            self._manifests[url] = fetch(url, timeout=self.config.timeout, attempts=self.config.attempts)
        return self._manifests[url]

    def on_page_markdown(self, markdown: str, page, **kwargs):
        blocks = list(fenced_blocks(markdown))
        if not blocks:
            return markdown
        lines = markdown.split("\n")
        where = page.file.src_uri
        tokens = self._pages.setdefault(where, [])
        for start, end, indent, text, kind in reversed(blocks):
            try:
                options = yaml.safe_load(text) or {}
                if not isinstance(options, dict) or not isinstance(options.get("manifest"), str):
                    raise GalleryError("the block needs manifest: <the gallery manifest's URL>")
                url = options.pop("manifest")
                ref = options.pop("ref") if "ref" in options else self.config.ref
                html = KINDS[kind](self._manifest(url, ref), **options)
            except yaml.YAMLError as e:
                raise PluginError(f"{kind} in {where}: the block isn't valid YAML: {e}") from e
            except (GalleryError, TypeError) as e:
                raise PluginError(f"{kind} in {where}: {e}") from e
            # A token Markdown leaves alone, swapped for the HTML once the page is HTML (on_page_content).
            token = f"VISUALCIGALLERY{secrets.token_hex(8)}"
            self._html[token] = html
            tokens.append(token)
            lines[start:end] = ["", indent + token, ""]
        return "\n".join(lines)

    def on_page_content(self, html: str, page, **kwargs):
        where = page.file.src_uri
        for token in self._pages.pop(where, []):
            gallery = self._html.pop(token).rstrip("\n")
            # A paragraph of its own, or (in a tight list item, or raw HTML) the bare token.
            if f"<p>{token}</p>" in html:
                html = html.replace(f"<p>{token}</p>", gallery)
            elif token in html:
                html = html.replace(token, gallery)
            else:
                raise PluginError(f"visualci-gallery in {where}: a gallery block didn't make it into the page's HTML")
        return html
