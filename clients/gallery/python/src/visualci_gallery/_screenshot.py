"""One screenshot from the gallery's manifest, for a page or a README: an <img>, or a <picture> that shows the dark shot
when the reader's setting is dark (contract/SPEC.md, "A single screenshot"). A port of the JS library's screenshot.ts.
"""

from __future__ import annotations

import re
from typing import Any

from ._model import (
    _EXTENSION,
    _check_manifest,
    _fail,
    _is_dimensions,
    _opt,
    _resolve_dimensions,
    build_model,
    parse_shot,
)
from ._render import escape

_SPACES = re.compile(r"[\t\n\r ]+")
_PUNCTUATION = re.compile(r"[!-/:-@\[-`{-~]")
_URL_SPECIAL = re.compile(r"[\\()&]")


def _given(v: Any) -> bool:
    return v is not None


def _check(value: Any, key: str, ok) -> None:
    if _given(value) and not ok(value):
        _fail(f"screenshot option {key} is invalid")


def _screen_items(group: dict[str, Any], screen: str, dims: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The screen's items in its group. When every one is a 2x shot, a 1x copy of each follows them: the 2x shots at
    half their size. Otherwise the screen is the gallery's, 2x shots only as 2x copies."""
    items = [item for item in group["items"] if parse_shot(item["name"], dims)["key"] == screen]
    if not all(parse_shot(item["name"], dims)["x2"] for item in items):
        return items
    halves = []
    for item in items:
        width = (item["width"] + 1) // 2
        height = (2 * item["height"] * width + item["width"]) // (2 * item["width"])
        name = re.sub(r"-2x$", "", _EXTENSION.sub("", item["name"]))
        halves.append({"name": name, "url": item["url"], "width": width, "height": height, "thumb": item.get("thumb")})
    return items + halves


def _pick(v: dict[str, Any], thumb: bool) -> dict[str, Any]:
    if thumb:
        t = v["thumb"]
        return {"src": t["url"], "src2x": None, "width": t["width"], "height": t["height"]}
    src2x = v["url2x"] if v["url2x"] is not None and v["url2x"] != v["url"] else None
    return {"src": v["url"], "src2x": src2x, "width": v["width"], "height": v["height"]}


def _shown(manifest: Any, options: dict[str, Any]) -> dict[str, Any]:
    _check_manifest(manifest)
    dims = _resolve_dimensions(_opt(options.get("dimensions"), _is_dimensions, "dimensions"))

    def keys(dim: str) -> list[str]:
        return [v["key"] for v in next(d for d in dims if d["key"] == dim)["values"]]

    screen = options.get("screen")
    if not isinstance(screen, str) or screen == "":
        _fail("screenshot option screen is required")
    _check(options.get("group"), "group", lambda v: isinstance(v, str))
    _check(options.get("theme"), "theme", lambda v: isinstance(v, str) and v in keys("theme"))
    _check(options.get("size"), "size", lambda v: isinstance(v, str) and v in keys("size"))
    _check(options.get("alt"), "alt", lambda v: isinstance(v, str))
    _check(options.get("link"), "link", lambda v: isinstance(v, bool))
    _check(options.get("thumb"), "thumb", lambda v: isinstance(v, bool))
    _check(options.get("loading"), "loading", lambda v: v in ("lazy", "eager"))

    def has(g: dict[str, Any]) -> bool:
        return any(parse_shot(item["name"], dims)["key"] == screen for item in g["items"])

    if _given(options.get("group")):
        group = next((g for g in manifest["groups"] if g["name"] == options["group"]), None)
        if group is None:
            _fail(f"the gallery manifest has no group {options['group']}")
        if not has(group):
            _fail(f"gallery group {group['name']} has no screen {screen}")
    else:
        group = next((g for g in manifest["groups"] if has(g)), None)
        if group is None:
            _fail(f"the gallery manifest has no screen {screen}")
    model = build_model(
        {"groups": [{"name": group["name"], "title": group.get("title"), "items": _screen_items(group, screen, dims)}]},
        dimensions=options.get("dimensions"),
        groups=options.get("groups"),
    )
    sc = model["groups"][0]["screens"][0]
    order = [d["key"] for d in model["dimensions"]]
    # The values shown: each dimension's option, else the first value of the screen's first variant that has the values
    # chosen so far.
    choice: dict[str, str] = {}
    for k in order:
        asked = options.get(k) if k in ("theme", "size") else None
        if _given(asked):
            choice[k] = asked
            continue
        fits = next((v for v in sc["variants"] if all(v["values"][c] == x for c, x in choice.items())), None)
        choice[k] = (fits or sc["variants"][0])["values"][k]

    def find(c: dict[str, str]) -> dict[str, Any] | None:
        return next((v for v in sc["variants"] if all(v["values"][k] == c[k] for k in order)), None)

    v = find(choice)
    if v is None:
        _fail(f"gallery screen {screen} in group {group['name']} has no {' '.join(choice[k] for k in order)} screenshot")
    # The dark shot, for readers whose setting is dark, when no theme was asked for; not when it's the same image.
    found = None
    if not _given(options.get("theme")) and choice["theme"] != "dark":
        found = find({k: "dark" if k == "theme" else choice[k] for k in order})
    dv = found if found is not None and (found["url"] != v["url"] or found["url2x"] != v["url2x"]) else None
    # The small copies only when every image shown has one, so light and dark readers see the same size.
    thumb = options.get("thumb") is True and v["thumb"] is not None and (dv is None or dv["thumb"] is not None)
    alt = options["alt"] if _given(options.get("alt")) else sc["title"]
    alt = _SPACES.sub(" ", alt)
    alt = alt[1:] if alt.startswith(" ") else alt
    alt = alt[:-1] if alt.endswith(" ") else alt
    return {
        "light": _pick(v, thumb),
        "dark": _pick(dv, thumb) if dv is not None else None,
        "href": v["url"],
        "link": options.get("link") is True,
        "alt": alt,
        "loading": options.get("loading") or "lazy",
    }


def _srcset(p: dict[str, Any]) -> str:
    if p["src2x"] is None:
        return escape(p["src"])
    return f"{escape(p['src'])}, {escape(p['src2x'])} 2x"


def _picture_html(s: dict[str, Any]) -> str:
    light = s["light"]
    img = (
        f'<img src="{escape(light["src"])}"'
        + (f' srcset="{_srcset(light)}"' if light["src2x"] is not None else "")
        + f' width="{light["width"]}" height="{light["height"]}" alt="{escape(s["alt"])}"'
        + f' loading="{s["loading"]}" decoding="async">'
    )
    open_a = f'<a href="{escape(s["href"])}">' if s["link"] else ""
    close_a = "</a>" if s["link"] else ""
    dark = s["dark"]
    if dark is None:
        return f"{open_a}{img}{close_a}\n"
    source = (
        f'<source media="(prefers-color-scheme: dark)" srcset="{_srcset(dark)}"'
        f' width="{dark["width"]}" height="{dark["height"]}">'
    )
    return "\n".join([f"{open_a}<picture>", source, img, f"</picture>{close_a}"]) + "\n"


def screenshot(manifest: Any, **options: Any) -> str:
    """One screenshot as HTML: an <img>, or a <picture> with the dark shot for readers whose setting is dark. Options:
    screen (its key, required), group, theme, size, alt, link, thumb, loading, and the gallery's dimensions and groups.
    Raises GalleryError when the manifest or the options are invalid, or the screen has no shot for what's asked."""
    return _picture_html(_shown(manifest, _options(options)))


def screenshot_markdown(manifest: Any, **options: Any) -> str:
    """One screenshot for a README: Markdown's ![alt](url), linked with link=True, or the HTML <picture> when it has a
    dark shot. The same options as screenshot()."""
    s = _shown(manifest, _options(options))
    if s["dark"] is not None:
        return _picture_html(s)
    image = f"![{_PUNCTUATION.sub(lambda m: chr(92) + m.group(0), s['alt'])}]({_markdown_url(s['light']['src'])})"
    return (f"[{image}]({_markdown_url(s['href'])})" if s["link"] else image) + "\n"


def _markdown_url(url: str) -> str:
    return _URL_SPECIAL.sub(lambda m: "\\" + m.group(0), url)


_NAMES = ("screen", "group", "theme", "size", "alt", "link", "thumb", "loading", "dimensions", "groups")


def _options(options: dict[str, Any]) -> dict[str, Any]:
    for k in options:
        if k not in _NAMES:
            raise TypeError(f"screenshot() got an unexpected keyword argument '{k}'")
    return options
