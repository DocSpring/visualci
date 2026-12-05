"""The gallery's model from a VisualCI public gallery manifest (contract/SPEC.md): a line-for-line port of the JS
library's model.ts, so every renderer gives the same model and markup."""

from __future__ import annotations

import math
import re
import sys
from typing import Any

DEFAULT_TITLE = "Screenshots"
SEE_ALL_TEXT = "See all screenshots"
SIZES = ("desktop", "phone")
THEMES = ("light", "dark")

# Whole-string matches (re.fullmatch), ASCII digits only and "any character" including line breaks, so every
# language's regex engine agrees (contract/SPEC.md, "A shot's name").
_EXTENSION = re.compile(r"\.(?:[pP][nN][gG]|[jJ][pP][eE]?[gG]|[wW][eE][bB][pP])\Z")
_WIDTH_THEME = re.compile(r"([0-9]+)-(light|dark)(-2x)?")
_SCREEN_THEME = re.compile(r"([\s\S]+?)-(light|dark)(?:-([0-9]+))?(-2x)?")
_ABSOLUTE = re.compile(r"[hH][tT][tT][pP][sS]?://[^\x00-\x20\x7f]+")
_CONTROL = re.compile(r"[\x00-\x20\x7f]")
_SCHEME = re.compile(r"[A-Za-z][A-Za-z0-9+.-]*:")
_ID = re.compile(r"[A-Za-z][A-Za-z0-9_-]*")


class GalleryError(Exception):
    """The manifest can't be read, it or the options are invalid, or nothing in it can be shown."""


def _fail(message: str) -> Any:
    raise GalleryError(message)


def _integral(v: Any) -> bool:
    """An integer as JSON has it: Python's int (not bool), or a float with no fraction (JavaScript can't tell 1440
    from 1440.0)."""
    if isinstance(v, bool):
        return False
    if isinstance(v, int):
        # As JavaScript reads it: one past a double's range is Infinity there, so not an integer.
        return abs(v) <= _MAX_DOUBLE
    return isinstance(v, float) and math.isfinite(v) and v.is_integer()


_MAX_DOUBLE = int(sys.float_info.max)


# The largest width or height (SPEC.md, "Validation"): the density maths stays exact in every language.
MAX_SIZE = 1_000_000


def _is_size(v: Any) -> bool:
    return _integral(v) and 0 < v <= MAX_SIZE


# The largest size in bytes or preload cap: a whole number every language holds exactly.
MAX_CAP = 1_000_000_000_000
# The preloader's caps when the site sets none (contract/SPEC.md, "Options").
PRELOAD_DEFAULTS = {"fold": 250, "count": 500, "bytes": 50_000_000, "parallel": 4}


def _is_bytes(v: Any) -> bool:
    """A size in bytes: a whole number from 0 to 10^12."""
    return _integral(v) and 0 <= v <= MAX_CAP


def _is_thumb(t: Any) -> bool:
    return (
        isinstance(t, dict)
        and isinstance(t.get("url"), str)
        and bool(_ABSOLUTE.fullmatch(t["url"]))
        and _is_size(t.get("width"))
        and _is_size(t.get("height"))
        and (t.get("bytes") is None or _is_bytes(t["bytes"]))
    )


def _is_preload(v: Any) -> bool:
    """True, False, or {fold, count, bytes, parallel}, each None or a whole number in range."""
    if isinstance(v, bool):
        return True
    return isinstance(v, dict) and all(
        k in PRELOAD_DEFAULTS
        and (x is None or (_integral(x) and (1 if k == "parallel" else 0) <= x <= (8 if k == "parallel" else MAX_CAP)))
        for k, x in v.items()
    )


def _preload_model(v: Any) -> Any:
    """None: preloading with the defaults. "off": none. Else every cap, filled in from the defaults."""
    if v is None or v is True:
        return None
    if v is False:
        return "off"
    return {k: int(v[k]) if v.get(k) is not None else d for k, d in PRELOAD_DEFAULTS.items()}


def _bytes_or_none(v: Any) -> int | None:
    return int(v) if v is not None else None


def parse_shot(name: str, width: int, height: int, size: str | None = None) -> dict[str, Any]:
    """How a manifest name pairs: `<screen>-<theme>[-<width>][-2x]`, or `<screen>/<width>-<theme>[-2x]`. A name in
    neither shape is a screen of its own, in both themes. Under 768 wide is a phone; with no width, a portrait image
    is a phone and a landscape one a desktop, unless `size` says."""
    parts = _EXTENSION.sub("", name).split("/")
    last = parts.pop()
    folder = "/".join(parts)

    # A width in a name can have any number of digits, and leading zeros don't count ("0390" is 390): past 18 more it's
    # too big to matter (desktop, never scaled), and int() of a few thousand digits would raise.
    def value(w: str) -> int | None:
        digits = w.lstrip("0") or "0"
        return int(digits) if len(digits) <= 18 else None

    def sized(w: str | None) -> str:
        if w is not None:
            n = value(w)
            return "phone" if n is not None and n < 768 else "desktop"
        return size or ("phone" if height > width else "desktop")

    def css(w: str | None) -> int | None:
        return value(w) if w is not None else None

    m = _WIDTH_THEME.fullmatch(last)
    if m and folder:
        return {"key": folder, "theme": m[2], "size": sized(m[1]), "x2": bool(m[3]), "css_width": css(m[1])}
    m = _SCREEN_THEME.fullmatch(last)
    if m:
        key = f"{folder}/{m[1]}" if folder else m[1]
        return {"key": key, "theme": m[2], "size": sized(m[3]), "x2": bool(m[4]), "css_width": css(m[3])}
    key = f"{folder}/{last}" if folder else last
    return {"key": key, "theme": None, "size": sized(None), "x2": False, "css_width": None}


def humanize(segments: list[str]) -> str:
    """`["billing", "free"]` → "Billing, free"."""
    text = ", ".join(re.sub(r"[-_]+", " ", s).strip(" ") for s in segments)
    return text[:1].upper() + text[1:]


def slugify(name: str) -> str:
    """A group's name as an id: ASCII lower case, runs of anything else as one hyphen."""
    lowered = re.sub(r"[A-Z]", lambda m: m[0].lower(), name)
    return re.sub(r"[^a-z0-9]+", "-", lowered).strip("-") or "group"


def _common_folder(keys: list[str]) -> list[str]:
    folders = [k.split("/")[:-1] for k in keys]
    if not folders:
        return []
    common = folders[0]
    for f in folders[1:]:
        i = 0
        while i < len(common) and i < len(f) and common[i] == f[i]:
            i += 1
        common = common[:i]
    return common


def _rank_by(order: list[str] | None):
    items = order or []

    def rank(key: str) -> int:
        return items.index(key) if key in items else len(items)

    return rank


def _safe_href(value: str) -> bool:
    if _ABSOLUTE.fullmatch(value):
        return True
    return value != "" and not _CONTROL.search(value) and not _SCHEME.match(value)


def _opt(value: Any, check, what: str) -> Any:
    """An option's value, with None meaning absent."""
    if value is None:
        return None
    if not check(value):
        _fail(f"gallery option {what} is invalid")
    return value


def _texts(keys: tuple[str, ...]):
    def check(v: Any) -> bool:
        return isinstance(v, dict) and all(
            isinstance(entry, dict) and all(k in keys and (x is None or isinstance(x, str)) for k, x in entry.items())
            for entry in v.values()
        )

    return check


def _group_options(v: Any) -> bool:
    def ok(k: str, x: Any) -> bool:
        if k == "title":
            return x is None or isinstance(x, str)
        if k == "size":
            return x is None or x in SIZES
        if k == "fit":
            return x is None or x in ("cover", "contain")
        return False

    return isinstance(v, dict) and all(
        isinstance(entry, dict) and all(ok(k, x) for k, x in entry.items()) for entry in v.values()
    )


def _strings(v: Any) -> bool:
    return isinstance(v, list) and all(isinstance(x, str) for x in v)


def _check_manifest(manifest: Any) -> None:
    """The manifest's shape (contract/SPEC.md, "Validation"): anything else is refused."""
    if not isinstance(manifest, dict) or not isinstance(manifest.get("groups"), list):
        _fail("not a gallery manifest: it has no groups")
    for i, g in enumerate(manifest["groups"]):
        if not isinstance(g, dict) or not isinstance(g.get("name"), str) or g["name"] == "":
            _fail(f"gallery manifest group {i} has no name")
        if g.get("title") is not None and not isinstance(g["title"], str):
            _fail(f"gallery manifest group {g['name']}: its title isn't a string")
        if not isinstance(g.get("items"), list):
            _fail(f"gallery manifest group {g['name']} has no items")
        for j, item in enumerate(g["items"]):
            where = f"gallery manifest group {g['name']}, item {j}"
            if not isinstance(item, dict) or not isinstance(item.get("name"), str) or item["name"] == "":
                _fail(f"{where} has no name")
            if not isinstance(item.get("url"), str) or not _ABSOLUTE.fullmatch(item["url"]):
                _fail(f"{where} ({item['name']}): its url isn't an http(s) URL")
            if not _is_size(item.get("width")) or not _is_size(item.get("height")):
                _fail(f"{where} ({item['name']}): its width and height aren't whole numbers from 1 to {MAX_SIZE}")
            if item.get("bytes") is not None and not _is_bytes(item["bytes"]):
                _fail(f"{where} ({item['name']}): its bytes isn't a whole number")
            if item.get("thumb") is not None and not _is_thumb(item["thumb"]):
                _fail(f"{where} ({item['name']}): its thumb needs an http(s) url, a width and a height")


_UNSET: Any = object()


def build_model(
    manifest: Any,
    *,
    title: Any = _UNSET,
    heading_level: Any = None,
    id: Any = None,
    screens: Any = None,
    order: Any = None,
    groups: Any = None,
    group_order: Any = None,
    credit: Any = None,
    layout: Any = None,
    theme_switch: Any = None,
    see_all: Any = None,
    preload: Any = None,
) -> dict[str, Any]:
    """The manifest as the gallery shows it (contract/SPEC.md), as a dict with the keys of the fixtures' model.json.
    Raises GalleryError when it or the options are invalid, or nothing in it can be shown."""
    _check_manifest(manifest)
    level = _opt(heading_level, _integral, "headingLevel")
    heading = min(max(int(level) if level is not None else 2, 1), 4)
    title = DEFAULT_TITLE if title is _UNSET else _opt(title, lambda v: isinstance(v, str), "title")
    gid = _opt(id, lambda v: isinstance(v, str) and bool(_ID.fullmatch(v)), "id") or "vg"
    screens_opt = _opt(screens, _texts(("title", "caption")), "screens") or {}
    groups_opt = _opt(groups, _group_options, "groups") or {}
    order = _opt(order, _strings, "order")
    group_order = _opt(group_order, _strings, "groupOrder")
    credit = _opt(credit, lambda v: isinstance(v, bool), "credit")
    credit = True if credit is None else credit
    switch = _opt(theme_switch, lambda v: isinstance(v, bool), "themeSwitch")
    switch = True if switch is None else switch
    layout = _opt(layout, lambda v: v in ("grid", "strip"), "layout") or "grid"
    see_all = _opt(
        see_all,
        lambda v: isinstance(v, dict)
        and isinstance(v.get("href"), str)
        and _safe_href(v["href"])
        and (v.get("text") is None or isinstance(v["text"], str)),
        "seeAll",
    )
    preload = _opt(preload, _is_preload, "preload")
    slugs: set[str] = set()

    built: list[dict[str, Any]] = []
    for g in manifest["groups"]:
        group_set = groups_opt.get(g["name"]) or {}
        found: dict[str, dict[str, dict[str, Any]]] = {}
        for item in g["items"]:
            w, h = int(item["width"]), int(item["height"])
            shot = parse_shot(item["name"], w, h, group_set.get("size"))
            variants = found.setdefault(shot["key"], {})
            for theme in [shot["theme"]] if shot["theme"] else THEMES:
                v = variants.setdefault(
                    f"{shot['size']}-{theme}",
                    {
                        "size": shot["size"],
                        "theme": theme,
                        "url": "",
                        "url2x": None,
                        "width": 0,
                        "height": 0,
                        "bytes": None,
                        "bytes2x": None,
                        "thumb": None,
                    },
                )
                if shot["x2"]:
                    if v["url2x"] is None:
                        v["url2x"] = item["url"]
                        v["bytes2x"] = _bytes_or_none(item.get("bytes"))
                elif v["url"] == "":
                    # An image wider than the width its name gives was taken at a higher density: shown at the
                    # name's width, its height rounded half up in integers (the same in every language).
                    cw = shot["css_width"]
                    if cw is not None and w > cw:
                        v.update(url=item["url"], width=cw, height=(2 * h * cw + w) // (2 * w))
                    else:
                        v.update(url=item["url"], width=w, height=h)
                    t = item.get("thumb")
                    v["bytes"] = _bytes_or_none(item.get("bytes"))
                    v["thumb"] = (
                        {
                            "url": t["url"],
                            "width": int(t["width"]),
                            "height": int(t["height"]),
                            "bytes": _bytes_or_none(t.get("bytes")),
                        }
                        if t is not None
                        else None
                    )
        # The screens that have something to show; titles are made from these keys only.
        kept = []
        for key, variants in found.items():
            shown = sorted(
                (v for v in variants.values() if v["url"] != ""),
                key=lambda v: (SIZES.index(v["size"]), THEMES.index(v["theme"])),
            )
            if shown:
                kept.append((key, shown))
        # A screen shows both themes at each of its sizes: one theme's image never stands in for the other's.
        for key, variants in kept:
            for v in variants:
                if not any(o["size"] == v["size"] and o["theme"] != v["theme"] for o in variants):
                    other = "dark" if v["theme"] == "light" else "light"
                    _fail(
                        f"gallery screen {key} in group {g['name']} has a {v['theme']} {v['size']} screenshot "
                        f"but no {other} one"
                    )
        if not kept:
            continue
        prefix = len(_common_folder([key for key, _ in kept]))
        rank = _rank_by(order)
        listed = []
        for key, variants in kept:
            screen = screens_opt.get(key) or {}
            listed.append(
                {
                    "key": key,
                    "title": screen.get("title") if screen.get("title") is not None else humanize(key.split("/")[prefix:]),
                    "caption": screen.get("caption"),
                    "variants": variants,
                }
            )
        listed.sort(key=lambda sc: (rank(sc["key"]), sc["key"]))

        slug = slugify(g["name"])
        n = 2
        while slug in slugs:
            slug = f"{slugify(g['name'])}-{n}"
            n += 1
        slugs.add(slug)
        group_title = group_set.get("title")
        if group_title is None:
            group_title = g.get("title") if g.get("title") is not None else g["name"]
        built.append(
            {
                "name": g["name"],
                "title": group_title,
                "slug": slug,
                "fit": group_set.get("fit") or "cover",
                "sizes": [s for s in SIZES if any(v["size"] == s for sc in listed for v in sc["variants"])],
                "screens": listed,
            }
        )
    if not built:
        _fail("the gallery manifest has no screenshots to show")

    # Named groups first; the rest keep the manifest's order (the sort is stable).
    group_rank = _rank_by(group_order)
    built.sort(key=lambda g: group_rank(g["name"]))

    return {
        "layout": layout,
        "themeSwitch": layout == "grid" and switch,
        "seeAll": (
            {"href": see_all["href"], "text": see_all["text"] if see_all.get("text") is not None else SEE_ALL_TEXT}
            if see_all
            else None
        ),
        "title": title,
        "label": title if title is not None else DEFAULT_TITLE,
        "headingLevel": heading,
        "id": gid,
        "credit": credit,
        "preload": _preload_model(preload),
        "groups": built,
    }
