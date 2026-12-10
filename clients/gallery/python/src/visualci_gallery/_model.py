"""The gallery's model from a VisualCI public gallery manifest (contract/SPEC.md): a line-for-line port of the JS
library's model.ts, so every renderer gives the same model and markup."""

from __future__ import annotations

import math
import re
import sys
from typing import Any

from ._humanize import humanize

# The gallery's own words (contract/SPEC.md, "Text"): the `text` option changes any of them. `{title}` in "open" is
# the screen's title; `{link}` in "credit" is the link to VisualCI. "label" is the default title, and the gallery's
# name when its title is None. "and" joins the values in an image's alt text.
TEXT_DEFAULTS: dict[str, str] = {
    "label": "Screenshots",
    "open": "{title}: view full size",
    "previous": "Previous screen",
    "next": "Next screen",
    "close": "Close",
    "back": "Scroll back",
    "forward": "Scroll forward",
    "credit": "Screenshots by {link}",
    "and": " and ",
    "search": "Search screens",
    "empty": "No screens match",
    "new": "New",
    "change": "New in {title}: see what changed",
    "version": "Version",
    "latest": "Latest",
}
# The search box's default threshold: shown once the gallery has this many screens.
SEARCH_FROM = 40
# The New badge's default window, in days.
NEW_DAYS = 30
SEE_ALL_TEXT = "See all screenshots"
# The built-in dimensions (contract/SPEC.md, "Dimensions"): the `dimensions` option changes them and adds others.
DEFAULT_DIMENSIONS: list[dict[str, Any]] = [
    {
        "key": "theme",
        "label": "Theme",
        "missing": "error",
        "values": [
            {"key": "light", "label": "Light", "below": None, "shape": None},
            {"key": "dark", "label": "Dark", "below": None, "shape": None},
        ],
    },
    {
        "key": "size",
        "label": "Screen size",
        "missing": "hide",
        "values": [
            {"key": "desktop", "label": "Desktop", "below": None, "shape": None},
            {"key": "phone", "label": "Phone", "below": 768, "shape": None},
        ],
    },
]
MISSING = ("error", "hide", "first")

# Whole-string matches (re.fullmatch), ASCII digits only and "any character" including line breaks, so every
# language's regex engine agrees (contract/SPEC.md, "A shot's name").
_EXTENSION = re.compile(r"\.(?:[pP][nN][gG]|[jJ][pP][eE]?[gG]|[wW][eE][bB][pP])\Z")
_KEY = re.compile(r"[a-z0-9]+(-[a-z0-9]+)*")
_DIGITS = re.compile(r"[0-9]+")
_ENDS_2X = re.compile(r"(?:^|-)2x\Z")
_ABSOLUTE = re.compile(r"[hH][tT][tT][pP][sS]?://[^\x00-\x20\x7f]+")
_CONTROL = re.compile(r"[\x00-\x20\x7f]")
_SCHEME = re.compile(r"[A-Za-z][A-Za-z0-9+.-]*:")
_ID = re.compile(r"[A-Za-z][A-Za-z0-9_-]*")
# Path mode\'s base: a path from the root, with nothing a browser would drop or read as a query or fragment.
_TAB_PATHS = re.compile(r"/[^\x00-\x20\x7f?#\\]*")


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


_COLOR = re.compile(r"#[0-9A-Fa-f]{6}")
_THUMBHASH = re.compile(r"(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?")


def _color_or_none(v: Any) -> str | None:
    """An item's color when it's #rrggbb (either case), lower-cased; anything else is ignored, never an error."""
    return v.lower() if isinstance(v, str) and _COLOR.fullmatch(v) else None


def _thumbhash_or_none(v: Any) -> str | None:
    """An item's thumbhash when it's 8 to 100 characters of standard padded base64; anything else is ignored."""
    return v if isinstance(v, str) and 8 <= len(v) <= 100 and _THUMBHASH.fullmatch(v) else None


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


def _copy_dimensions(dimensions: list[dict[str, Any]]) -> list[dict[str, Any]]:
    return [{**d, "values": [dict(v) for v in d["values"]]} for d in dimensions]


# A width past 18 digits is too big to matter (the open size, never scaled), and int() of a few thousand digits would
# raise: it's held as this.
_HUGE_WIDTH = 10**18


def _width(token: str) -> int:
    """A CSS width's value: leading zeros don't count ("0390" is 390)."""
    digits = token.lstrip("0") or "0"
    return int(digits) if len(digits) <= 18 else _HUGE_WIDTH


def parse_shot(name: str, dimensions: list[dict[str, Any]] | None = None) -> dict[str, Any]:
    """How a manifest name pairs: trailing `-`-separated tokens that are value keys, a CSS width and `2x` are peeled
    off the end, and the rest is the screen's key (contract/SPEC.md, "A shot's name"). Returns {key, values, x2,
    css_width}, `values` the value each dimension the name names has, by dimension key."""
    dims = DEFAULT_DIMENSIONS if dimensions is None else dimensions
    base = _EXTENSION.sub("", name)
    parts = base.split("/")
    last = parts.pop()
    folder = "/".join(parts)
    owner: dict[str, str] = {}
    for d in dims:
        for v in d["values"]:
            owner[v["key"]] = d["key"]
    tokens = last.split("-")
    x2 = False
    if tokens and tokens[-1] == "2x":
        tokens.pop()
        x2 = True
    values: dict[str, str] = {}
    css_width: int | None = None
    named = False
    while True:
        peeled = False
        for n in range(len(tokens), 0, -1):
            candidate = "-".join(tokens[len(tokens) - n :])
            dim = owner.get(candidate)
            if dim is not None and dim not in values:
                values[dim] = candidate
                del tokens[len(tokens) - n :]
                named = peeled = True
                break
        if peeled:
            continue
        if css_width is None and tokens and _DIGITS.fullmatch(tokens[-1]):
            css_width = _width(tokens.pop())
            continue
        break
    # `<screen>/<width>` (the last part only a width, under a folder) pairs by its folder.
    width_only = css_width is not None and not tokens and folder != ""
    if (not named and not width_only) or (not tokens and folder == ""):
        return {"key": base, "values": {}, "x2": False, "css_width": None}
    rest = "-".join(tokens)
    key = folder if not tokens else f"{folder}/{rest}" if folder else rest
    return {"key": key, "values": values, "x2": x2, "css_width": css_width}


def _size_of(shot: dict[str, Any], sizes: list[dict[str, Any]], width: int, height: int, group_size: str | None) -> str:
    """A shot's size: the one its name gives, else the one its CSS width falls under, else the group's, else by the
    image's shape."""
    if "size" in shot["values"]:
        return shot["values"]["size"]
    open_size = next(v for v in sizes if v["below"] is None)["key"]
    bounded = sorted((v for v in sizes if v["below"] is not None), key=lambda v: v["below"])
    cw = shot["css_width"]
    if cw is not None:
        return next((v["key"] for v in bounded if cw < v["below"]), open_size)
    if group_size is not None:
        return group_size
    return bounded[0]["key"] if height > width and bounded else open_size


def _first(*values: Any) -> Any:
    """The first value that isn't None, else None."""
    return next((v for v in values if v is not None), None)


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


def _group_options(size_keys: list[str]):
    return lambda v: _is_group_options(v, size_keys)


def _is_group_options(v: Any, size_keys: list[str]) -> bool:
    def ok(k: str, x: Any) -> bool:
        if k == "title":
            return x is None or isinstance(x, str)
        if k == "size":
            return x is None or x in size_keys
        if k == "fit":
            return x is None or x in ("cover", "contain")
        if k in ("pageTitle", "description"):
            return x is None or isinstance(x, str)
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


    versions = manifest.get("versions")
    version = manifest.get("version")
    seen: set[str] = set()

    def listed(v: Any) -> bool:
        if not isinstance(v, dict) or not isinstance(v.get("key"), str) or not _KEY.fullmatch(v["key"]):
            return False
        if v["key"] == "latest" or v["key"] in seen:
            return False
        seen.add(v["key"])
        return (
            isinstance(v.get("label"), str)
            and v["label"] != ""
            and isinstance(v.get("manifest"), str)
            and bool(_ABSOLUTE.fullmatch(v["manifest"]))
            and v["manifest"].endswith(f"@{v['key']}.json")
        )

    valid = (versions is None or (isinstance(versions, list) and all(listed(v) for v in versions))) and (
        version is None or (isinstance(version, dict) and (version.get("key") is None or isinstance(version["key"], str)))
    )
    if not valid:
        _fail("the gallery manifest's versions are invalid")


# The options of the contract's table, by their contract names, in its order: what the Version switch carries.
# The transition's length when the options set none, per kind.
TRANSITION_MS = {"none": 0, "slide": 250, "crossfade": 150}
# The devices a transition can differ on, and its kind on each when the options set none.
DEVICES = ("mobile", "tablet", "desktop")
TRANSITION_DEFAULTS = {"mobile": "slide", "tablet": "slide", "desktop": "none"}


def _per_device(check):
    """One value for every device, or a dict of any of DEVICES, each None or a value."""

    def ok(v: Any) -> bool:
        if isinstance(v, dict):
            return all(k in DEVICES and (x is None or check(x)) for k, x in v.items())
        return check(v)

    return ok


def _pick(v: Any, device: str) -> Any:
    return v.get(device) if isinstance(v, dict) else v


OPTION_KEYS = (
    "title",
    "headingLevel",
    "id",
    "dimensions",
    "screens",
    "order",
    "groups",
    "groupOrder",
    "credit",
    "layout",
    "themeSwitch",
    "seeAll",
    "preload",
    "deepLinks",
    "text",
    "search",
    "zoom",
    "wrap",
    "transition",
    "transitionDuration",
    "newBadges",
    "versions",
    "tabPaths",
    "group",
)
_JSON_ESCAPES = {'"': '\\"', "\\": "\\\\", "\b": "\\b", "\t": "\\t", "\n": "\\n", "\f": "\\f", "\r": "\\r"}
_JSON_SPECIAL = re.compile(r'["\\\x00-\x1f]')


def _json_string(s: str) -> str:
    """A JSON string with only `"`, `\\` and U+0000 to U+001F escaped, the same bytes in every language."""
    return '"' + _JSON_SPECIAL.sub(lambda m: _JSON_ESCAPES.get(m[0], f"\\u{ord(m[0]):04x}"), s) + '"'


def canonical_json(value: Any) -> str:
    """JSON with every object's keys sorted by code point, no white space and whole numbers as integers
    (contract/SPEC.md, "The model": `versions.options`)."""
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        return str(int(value)) if value.is_integer() else repr(value)
    if isinstance(value, str):
        return _json_string(value)
    if isinstance(value, (list, tuple)):
        return "[" + ",".join(canonical_json(v) for v in value) + "]"
    if isinstance(value, dict):
        return "{" + ",".join(f"{_json_string(k)}:{canonical_json(value[k])}" for k in sorted(value)) + "}"
    raise TypeError(f"not JSON: {value!r}")


def options_json(options: dict[str, Any]) -> str:
    """The options as the Version switch carries them, by their contract names: those of the contract's table that
    are set (a None title too)."""
    return canonical_json(
        {k: options[k] for k in OPTION_KEYS if k in options and (options[k] is not None or k == "title")}
    )


def _versions_of(manifest: dict[str, Any], options: dict[str, Any], on: bool) -> dict[str, Any] | None:
    """The Version switch's model: the listed versions, the one shown and Latest's manifest."""
    listed = manifest.get("versions") or []
    if not on or not listed:
        return None
    versions = [{"key": v["key"], "label": v["label"], "manifest": v["manifest"]} for v in listed]
    key = (manifest.get("version") or {}).get("key")
    first = versions[0]
    return {
        "current": key if isinstance(key, str) and any(v["key"] == key for v in versions) else "latest",
        "latest": first["manifest"][: -len(f"@{first['key']}.json")] + ".json",
        "options": options_json(options),
        "list": versions,
    }


def _is_value_key(k: Any) -> bool:
    """Not only digits (a width), and not ending in "2x" (a name's last "2x" marks a high-density copy)."""
    return isinstance(k, str) and bool(_KEY.fullmatch(k)) and not _DIGITS.fullmatch(k) and not _ENDS_2X.search(k)


def _is_dimensions(items: Any) -> bool:
    """The `dimensions` option's shape (contract/SPEC.md, "Validation")."""
    if not isinstance(items, list):
        return False
    keys: set[str] = set()
    value_keys: set[str] = set()
    for d in items:
        if not isinstance(d, dict) or not all(k in ("key", "label", "missing", "values") for k in d):
            return False
        key = d.get("key")
        if not isinstance(key, str) or not _KEY.fullmatch(key) or key in keys:
            return False
        keys.add(key)
        built_in = key in ("theme", "size")
        if d.get("label") is not None and not isinstance(d["label"], str):
            return False
        if d.get("missing") is not None and d["missing"] not in MISSING:
            return False
        values = d.get("values")
        if values is None:
            if not built_in:
                return False
            continue
        if not isinstance(values, list) or not values:
            return False
        for v in values:
            if not isinstance(v, dict) or not all(k in ("key", "label", "below") for k in v):
                return False
            if not _is_value_key(v.get("key")) or v["key"] in value_keys:
                return False
            value_keys.add(v["key"])
            if v.get("label") is not None and not isinstance(v["label"], str):
                return False
            if v.get("below") is not None and (key != "size" or not _is_size(v["below"])):
                return False
        if key == "size" and not any(v.get("below") is None for v in values):
            return False
    # The built-in values a dimension doesn't replace still count.
    for base in DEFAULT_DIMENSIONS:
        if any(isinstance(x, dict) and x.get("key") == base["key"] and isinstance(x.get("values"), list) for x in items):
            continue
        for v in base["values"]:
            if v["key"] in value_keys:
                return False
            value_keys.add(v["key"])
    return True


def _resolve_dimensions(given: list[dict[str, Any]] | None) -> list[dict[str, Any]]:
    """The built-in dimensions with the option's changes, then the option's own."""
    given = given or []

    def resolve(d: dict[str, Any], base: dict[str, Any] | None) -> dict[str, Any]:
        label = d.get("label")
        if label is None:
            label = base["label"] if base else d["key"]
        missing = d.get("missing")
        if missing is None:
            missing = base["missing"] if base else "first"
        if d.get("values") is not None:
            values = [
                {
                    "key": v["key"],
                    "label": v["label"] if v.get("label") is not None else v["key"],
                    "below": int(v["below"]) if v.get("below") is not None else None,
                    "shape": None,
                }
                for v in d["values"]
            ]
        else:
            assert base is not None
            values = [dict(v) for v in base["values"]]
        return {"key": d["key"], "label": label, "missing": missing, "values": values}

    out = []
    for base in DEFAULT_DIMENSIONS:
        d = next((x for x in given if x["key"] == base["key"]), None)
        out.append(resolve(d, base) if d is not None else _copy_dimensions([base])[0])
    out.extend(resolve(d, None) for d in given if d["key"] not in ("theme", "size"))
    return out


def _combinations(dimensions: list[dict[str, Any]], values_for) -> list[dict[str, str]]:
    """Every combination of one value per dimension, the first dimension varying slowest, each in the order given."""
    out: list[dict[str, str]] = [{}]
    for d in dimensions:
        out = [{**c, d["key"]: k} for c in out for k in values_for(d)]
    return out


def _values_of(dimensions: list[dict[str, Any]], variants: list[dict[str, Any]]) -> dict[str, list[str]]:
    """The value keys some of `variants` have, per dimension, in each dimension's order."""
    return {
        d["key"]: [v["key"] for v in d["values"] if any(x["values"][d["key"]] == v["key"] for x in variants)]
        for d in dimensions
    }


def _with_shapes(dimensions: list[dict[str, Any]], groups: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Each size value's shape: portrait when more of its variants are taller than wide than aren't."""
    variants = [v for g in groups for sc in g["screens"] for v in sc["variants"]]
    for d in dimensions:
        if d["key"] != "size":
            continue
        for value in d["values"]:
            at = [x for x in variants if x["values"]["size"] == value["key"]]
            tall = sum(1 for x in at if x["height"] > x["width"])
            value["shape"] = "portrait" if tall > len(at) - tall else "landscape"
    return dimensions


def _combo_id(dimensions: list[dict[str, Any]], values: dict[str, str]) -> str:
    return ".".join(values[d["key"]] for d in dimensions)


_UNSET: Any = object()


def build_model(
    manifest: Any,
    *,
    title: Any = _UNSET,
    heading_level: Any = None,
    id: Any = None,
    dimensions: Any = None,
    screens: Any = None,
    order: Any = None,
    groups: Any = None,
    group_order: Any = None,
    credit: Any = None,
    layout: Any = None,
    theme_switch: Any = None,
    see_all: Any = None,
    preload: Any = None,
    deep_links: Any = None,
    text: Any = None,
    search: Any = None,
    zoom: Any = None,
    wrap: Any = None,
    transition: Any = None,
    transition_duration: Any = None,
    new_badges: Any = None,
    versions: Any = None,
    tab_paths: Any = None,
    group: Any = None,
) -> dict[str, Any]:
    """The manifest as the gallery shows it (contract/SPEC.md), as a dict with the keys of the fixtures' model.json.
    Raises GalleryError when it or the options are invalid, or nothing in it can be shown."""
    _check_manifest(manifest)
    options_given = {
        "title": title,
        "headingLevel": heading_level,
        "id": id,
        "dimensions": dimensions,
        "screens": screens,
        "order": order,
        "groups": groups,
        "groupOrder": group_order,
        "credit": credit,
        "layout": layout,
        "themeSwitch": theme_switch,
        "seeAll": see_all,
        "preload": preload,
        "deepLinks": deep_links,
        "text": text,
        "search": search,
        "zoom": zoom,
        "wrap": wrap,
        "transition": transition,
        "transitionDuration": transition_duration,
        "newBadges": new_badges,
        "versions": versions,
        "tabPaths": tab_paths,
        "group": group,
    }
    if title is _UNSET:
        del options_given["title"]
    level = _opt(heading_level, _integral, "headingLevel")
    heading = min(max(int(level) if level is not None else 2, 1), 4)
    title = _UNSET if title is _UNSET else _opt(title, lambda v: isinstance(v, str), "title")
    gid = _opt(id, lambda v: isinstance(v, str) and bool(_ID.fullmatch(v)), "id") or "vg"
    dims = _resolve_dimensions(_opt(dimensions, _is_dimensions, "dimensions"))
    size_values = next(d for d in dims if d["key"] == "size")["values"]
    screens_opt = _opt(screens, _texts(("title", "caption")), "screens") or {}
    groups_opt = _opt(groups, _group_options([v["key"] for v in size_values]), "groups") or {}
    order = _opt(order, _strings, "order")
    group_order = _opt(group_order, _strings, "groupOrder")
    credit = _opt(credit, lambda v: isinstance(v, bool), "credit")
    credit = False if credit is None else credit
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
    deep_links = _opt(deep_links, lambda v: isinstance(v, bool), "deepLinks")
    deep_links = True if deep_links is None else deep_links
    text_opt = (
        _opt(
            text,
            lambda v: isinstance(v, dict)
            and all(k in TEXT_DEFAULTS and (x is None or isinstance(x, str)) for k, x in v.items()),
            "text",
        )
        or {}
    )
    words = {k: text_opt[k] if text_opt.get(k) is not None else d for k, d in TEXT_DEFAULTS.items()}
    if title is _UNSET:
        title = words["label"]
    # A boolean, or a whole number in range: True is a boolean here, never the number 1.
    search = _opt(search, lambda v: isinstance(v, bool) or (_integral(v) and 0 <= v <= MAX_SIZE), "search")
    search = SEARCH_FROM if search is None else search
    zoom = _opt(zoom, lambda v: isinstance(v, bool), "zoom")
    zoom = True if zoom is None else zoom
    wrap = _opt(wrap, lambda v: isinstance(v, bool), "wrap")
    wrap = True if wrap is None else wrap
    transition = _opt(transition, _per_device(lambda v: v in TRANSITION_MS), "transition")
    transition_duration = _opt(
        transition_duration, _per_device(lambda v: _integral(v) and 0 <= v <= 5000), "transitionDuration"
    )
    kinds = {d: _pick(transition, d) or TRANSITION_DEFAULTS[d] for d in DEVICES}
    durations = {d: _pick(transition_duration, d) for d in DEVICES}
    durations = {d: TRANSITION_MS[kinds[d]] if ms is None else int(ms) for d, ms in durations.items()}
    new_badges = _opt(new_badges, lambda v: isinstance(v, bool) or (_integral(v) and 1 <= v <= 3650), "newBadges")
    new_badges = False if new_badges is None else new_badges
    versions = _opt(versions, lambda v: isinstance(v, bool), "versions") or False
    tab_paths = _opt(tab_paths, lambda v: isinstance(v, str) and bool(_TAB_PATHS.fullmatch(v)), "tabPaths")
    group = _opt(group, lambda v: isinstance(v, str), "group")
    slugs: set[str] = set()

    def rank_of(v: dict[str, Any]) -> list[int]:
        return [[x["key"] for x in d["values"]].index(v["values"][d["key"]]) for d in dims]

    built: list[dict[str, Any]] = []
    for g in manifest["groups"]:
        group_set = groups_opt.get(g["name"]) or {}
        shots = []
        for item in g["items"]:
            shot = parse_shot(item["name"], dims)
            size = _size_of(shot, size_values, int(item["width"]), int(item["height"]), group_set.get("size"))
            shots.append((item, {**shot, "values": {**shot["values"], "size": size}}))
        # The group's values of each dimension: those its items name, else the dimension's first.
        named: dict[str, list[str]] = {}
        for d in dims:
            keys = [v["key"] for v in d["values"] if any(shot["values"].get(d["key"]) == v["key"] for _, shot in shots)]
            named[d["key"]] = keys or [d["values"][0]["key"]]
        found: dict[str, dict[str, dict[str, Any]]] = {}
        sinces: dict[str, str] = {}
        # The snapshot pages of the items with each screen's newest since so far: the first that has one wins a tie.
        changes: dict[str, str | None] = {}
        # Each screen's title and caption from its items (the first that has one), under the screens option's.
        item_words: dict[str, dict[str, str]] = {}
        for item, shot in shots:
            variants = found.setdefault(shot["key"], {})
            mine = item_words.setdefault(shot["key"], {})
            for field, source in (("title", "title"), ("caption", "description")):
                text = item.get(source)
                if isinstance(text, str) and text != "":
                    mine.setdefault(field, text)
            # Compared by code point (Python's str order): VisualCI writes every time in the same RFC 3339 form, in UTC.
            since = item.get("since")
            snapshot = item.get("snapshot")
            snapshot = snapshot if isinstance(snapshot, str) and _ABSOLUTE.fullmatch(snapshot) else None
            if isinstance(since, str) and since != "":
                if shot["key"] not in sinces or since > sinces[shot["key"]]:
                    sinces[shot["key"]] = since
                    changes[shot["key"]] = snapshot
                elif since == sinces[shot["key"]] and changes.get(shot["key"]) is None:
                    changes[shot["key"]] = snapshot
            given = shot["values"]
            for values in _combinations(dims, lambda d: [given[d["key"]]] if d["key"] in given else named[d["key"]]):
                v = variants.setdefault(
                    _combo_id(dims, values),
                    {
                        "values": values,
                        "url": "",
                        "url2x": None,
                        "width": 0,
                        "height": 0,
                        "bytes": None,
                        "bytes2x": None,
                        "thumb": None,
                        "color": None,
                        "thumbhash": None,
                    },
                )
                if shot["x2"]:
                    if v["url2x"] is None:
                        v["url2x"] = item["url"]
                        v["bytes2x"] = _bytes_or_none(item.get("bytes"))
                elif v["url"] == "":
                    # An image wider than the width its name gives was taken at a higher density: shown at the
                    # name's width, its height rounded half up in integers (the same in every language).
                    w, h = int(item["width"]), int(item["height"])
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
                    v["color"] = _color_or_none(item.get("color"))
                    v["thumbhash"] = _thumbhash_or_none(item.get("thumbhash"))
        # The screens that have something to show; titles are made from these keys only.
        kept = []
        for key, variants in found.items():
            shown = sorted((v for v in variants.values() if v["url"] != ""), key=rank_of)
            if shown:
                kept.append((key, shown))
        if not kept:
            continue
        group_values = _values_of(dims, [v for _, variants in kept for v in variants])
        # Every combination a screen should have: the group's values of each "error" dimension, the screen's own of
        # the rest. One theme's picture never stands in for another's.
        for key, variants in kept:
            own = _values_of(dims, variants)
            have = {_combo_id(dims, v["values"]) for v in variants}
            for combo in _combinations(dims, lambda d: group_values[d["key"]] if d["missing"] == "error" else own[d["key"]]):
                keys = [combo[d["key"]] for d in dims]
                if ".".join(keys) not in have:
                    _fail(f"gallery screen {key} in group {g['name']} has no {' '.join(keys)} screenshot")
        prefix = len(_common_folder([key for key, _ in kept]))
        rank = _rank_by(order)
        listed = []
        for key, variants in kept:
            screen = screens_opt.get(key) or {}
            listed.append(
                {
                    "key": key,
                    "title": _first(
                        screen.get("title"), item_words.get(key, {}).get("title"), humanize(key.split("/")[prefix:])
                    ),
                    "caption": _first(screen.get("caption"), item_words.get(key, {}).get("caption")),
                    "since": sinces.get(key),
                    "change": changes.get(key),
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
                "pageTitle": group_set.get("pageTitle"),
                "description": group_set.get("description"),
                "values": group_values,
                "screens": listed,
            }
        )
    if not built:
        _fail("the gallery manifest has no screenshots to show")
    screen_count = sum(len(g["screens"]) for g in built)

    # Named groups first; the rest keep the manifest's order (the sort is stable).
    group_rank = _rank_by(group_order)
    built.sort(key=lambda g: group_rank(g["name"]))
    # The group shown first, by name or by slug (a route's last segment).
    shown = next((g for g in built if g["name"] == group), None) or next((g for g in built if g["slug"] == group), None)
    if group is not None and shown is None and not any(g["name"] == group for g in manifest["groups"]):
        _fail("gallery option group is invalid")

    return {
        "layout": layout,
        "themeSwitch": layout == "grid" and switch,
        "seeAll": (
            {"href": see_all["href"], "text": see_all["text"] if see_all.get("text") is not None else SEE_ALL_TEXT}
            if see_all
            else None
        ),
        "title": title,
        "label": title if title is not None else words["label"],
        "headingLevel": heading,
        "id": gid,
        "credit": credit,
        "preload": _preload_model(preload),
        "deepLinks": deep_links,
        "tabPaths": None if tab_paths is None else tab_paths.rstrip("/"),
        "group": (shown or built[0])["slug"],
        "text": words,
        "search": layout == "grid" and (search is True or (search is not False and screen_count >= search)),
        "zoom": zoom,
        "wrap": wrap,
        "transition": kinds,
        "transitionDuration": durations,
        "newBadges": None if new_badges is False else NEW_DAYS if new_badges is True else int(new_badges),
        "dimensions": _with_shapes(dims, built),
        "groups": built,
        "versions": _versions_of(manifest, options_given, versions and layout == "grid"),
    }
