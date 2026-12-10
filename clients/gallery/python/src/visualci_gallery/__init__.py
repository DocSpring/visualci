"""visualci-gallery: a screenshots page from a VisualCI public gallery manifest, rendered in Python as the gallery
contract's markup, byte for byte what the visualci-gallery JS library renders, so its script hydrates it.

    from visualci_gallery import fetch, render

    html = render(fetch("https://app.visualci.com/g/acme/web/gallery.json"), title=None)

fetch() raises GalleryError when the manifest can't be read; render() raises it when the manifest has nothing to show
or the options are invalid. There is no fallback: a static site's build fails rather than ship without screenshots.
"""

from __future__ import annotations

import http.client
import json
import re
import time
import urllib.error
import urllib.request
from importlib.resources import files
from typing import Any

from ._model import TEXT_DEFAULTS, GalleryError, build_model, humanize, options_json, parse_shot, slugify
from ._render import escape, render_model
from ._screenshot import screenshot, screenshot_markdown

__all__ = [
    "TEXT_DEFAULTS",
    "GalleryError",
    "build_model",
    "escape",
    "fetch",
    "humanize",
    "manifest_url",
    "options_json",
    "parse_shot",
    "render",
    "render_model",
    "screenshot",
    "screenshot_markdown",
    "slugify",
    "static_dir",
]


_NOT_KEY = re.compile(r"[^a-z0-9]+")
_ASCII_LOWER = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz")


def manifest_url(url: str, ref: Any = None) -> str:
    """The manifest to read: `url`, or with `ref` (a version's label or key, such as "v2.0.0"), that version's
    (`…/<project>/gallery@<key>.json`). The key is the server's: ASCII lower case, each run of anything else one hyphen, none at
    either end. Raises GalleryError('gallery option ref is invalid') for a ref that isn't a string, whose key is empty
    or "latest", or a URL that doesn't end in .json."""
    if ref is None:
        return url
    key = _NOT_KEY.sub("-", ref.translate(_ASCII_LOWER)).strip("-") if isinstance(ref, str) else ""
    if key in ("", "latest") or not url.endswith(".json"):
        raise GalleryError("gallery option ref is invalid")
    return f"{url[: -len('.json')]}@{key}.json"


def fetch(url: str, *, ref: Any = None, timeout: float = 20, attempts: int = 3) -> Any:
    """The manifest at `url`, parsed, or with `ref` (a version's label or key) that version's manifest (manifest_url).
    Raises GalleryError, naming the URL, when it can't be read (a network error, a timeout, a status other than 200,
    JSON that doesn't parse) after `attempts` tries, and before fetching anything when `ref` is invalid."""
    url = manifest_url(url, ref)
    attempts = max(int(attempts), 1)
    last: Exception | None = None
    for i in range(attempts):
        try:
            request = urllib.request.Request(url, headers={"Accept": "application/json"})
            with urllib.request.urlopen(request, timeout=timeout) as response:
                if response.status != 200:
                    raise OSError(f"HTTP {response.status}")
                return json.loads(response.read().decode("utf-8"))
        except urllib.error.HTTPError as e:
            e.close()
            last = OSError(f"HTTP {e.code}")
        except (OSError, ValueError, http.client.HTTPException) as e:
            last = e
        if i + 1 < attempts:
            time.sleep(i + 1)
    raise GalleryError(f"The screenshots gallery couldn't read {url}: {last}")


def render(manifest: Any, **options: Any) -> str:
    """The gallery's HTML for a parsed manifest. Options are the contract's, in Python spelling: title (None for no
    heading), heading_level, id, dimensions, screens, order, groups, group_order, credit, layout, theme_switch, see_all, preload,
    deep_links, tab_paths, group, text, search, zoom, wrap, transition, transition_duration, new_badges,
    versions.
    Raises GalleryError when the manifest or the options are invalid or nothing in the manifest can be shown."""
    return render_model(build_model(manifest, **options))


def static_dir():
    """The folder with the JS library's ES5 build and stylesheet (visualci_gallery/visualci_gallery.js and .css), for
    a site's static files. Django finds it as the app's static/ folder when visualci_gallery is in INSTALLED_APPS."""
    return files(__package__) / "static"
