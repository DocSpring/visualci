"""The gallery's HTML from its model: the markup every renderer emits byte for byte (contract/SPEC.md, "The markup"),
a line-for-line port of the JS library's render.ts."""

from __future__ import annotations

from typing import Any

from ._model import DEVICES, TRANSITION_DEFAULTS, TRANSITION_MS

Choice = dict[str, str]

_LINK = '<a href="https://visualci.com">VisualCI</a>'


def escape(s: str) -> str:
    """& < > " ' as entities: the only escaping the contract allows, so every language's output is the same."""
    return (
        s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;").replace("'", "&#39;")
    )


def _fill(text: str, name: str, html: str) -> str:
    """One of the gallery's words (Text), escaped, with every `{name}` in it replaced by `html`."""
    return escape(text).replace(name, html)


def _dim_switch(d: dict[str, Any], keys: list[str], place: str, current: str, gid: str) -> str:
    """A dimension's switch: segmented buttons for two or three values, a select-only combobox for more."""
    labels = {v["key"]: escape(v["label"]) for v in d["values"]}
    name = escape(d["label"])
    if len(keys) <= 3:
        return (
            f'<div class="vg-seg" role="group" aria-label="{name}" data-vg-dim="{d["key"]}">'
            + "".join(f'<button type="button" data-vg-set="{k}" aria-pressed="false">{labels[k]}</button>' for k in keys)
            + "</div>"
        )
    # "--" can't occur in a slug or a key, so these ids never meet another.
    lst = f"{gid}-{place}--{d['key']}"
    return (
        f'<div class="vg-combo" data-vg-dim="{d["key"]}">'
        f'<button type="button" class="vg-combo-button" role="combobox" aria-label="{name}" aria-haspopup="listbox"'
        f' aria-expanded="false" aria-controls="{lst}">{labels[current]}</button>'
        f'<ul class="vg-combo-list" role="listbox" id="{lst}" aria-label="{name}" hidden>'
        + "".join(
            f'<li role="option" id="{lst}--{k}" data-vg-set="{k}" aria-selected="false">{labels[k]}</li>' for k in keys
        )
        + "</ul></div>"
    )


def _version_switch(model: dict[str, Any], gid: str) -> str:
    """The Version switch: Latest, then each reported version, the one shown chosen in the markup."""
    v = model["versions"]
    every = [{"key": "latest", "label": model["text"]["latest"], "manifest": v["latest"]}, *v["list"]]
    name = escape(model["text"]["version"])

    def attrs(x: dict[str, Any]) -> str:
        return f'data-vg-set="{x["key"]}" data-vg-manifest="{escape(x["manifest"])}"'

    def chosen(x: dict[str, Any]) -> str:
        return "true" if x["key"] == v["current"] else "false"

    if len(every) <= 3:
        return (
            f'<div class="vg-seg" role="group" aria-label="{name}" data-vg-dim="@version">'
            + "".join(
                f'<button type="button" {attrs(x)} aria-pressed="{chosen(x)}">{escape(x["label"])}</button>'
                for x in every
            )
            + "</div>"
        )
    lst = f"{gid}-version"
    current = next(x for x in every if x["key"] == v["current"])
    return (
        '<div class="vg-combo" data-vg-dim="@version">'
        f'<button type="button" class="vg-combo-button" role="combobox" aria-label="{name}" aria-haspopup="listbox"'
        f' aria-expanded="false" aria-controls="{lst}">{escape(current["label"])}</button>'
        f'<ul class="vg-combo-list" role="listbox" id="{lst}" aria-label="{name}" hidden>'
        + "".join(
            f'<li role="option" id="{lst}--{x["key"]}" {attrs(x)} aria-selected="{chosen(x)}">{escape(x["label"])}</li>'
            for x in every
        )
        + "</ul></div>"
    )


def _switches(model: dict[str, Any], values: dict[str, list[str]], place: str, current: Choice, gid: str) -> str:
    """A switch for each dimension with two or more of `values` (not the theme's without its switch)."""
    return "".join(
        _dim_switch(d, values[d["key"]], place, current[d["key"]], gid)
        for d in model["dimensions"]
        if len(values[d["key"]]) > 1 and (d["key"] != "theme" or model["themeSwitch"])
    )


def _bytes_attrs(v: dict[str, Any]) -> str:
    """The sizes the preloader caps by, where the manifest gives them: of the card's image (src), of the full-size one
    when the card shows a thumbnail, and of the 2x copy."""
    thumb = v["thumb"]
    shown = thumb["bytes"] if thumb else v["bytes"]
    return (
        (f' data-vg-bytes="{shown}"' if shown is not None else "")
        + (f' data-vg-full-bytes="{v["bytes"]}"' if thumb and v["bytes"] is not None else "")
        + (f' data-vg-2x-bytes="{v["bytes2x"]}"' if v["url2x"] and v["bytes2x"] is not None else "")
    )


def _combo_of(model: dict[str, Any], values: Choice) -> str:
    return ".".join(values[d["key"]] for d in model["dimensions"])


def _card_combo(model: dict[str, Any], sc: dict[str, Any], choice: Choice) -> Choice:
    """A card's combination for a choice: its own first value of each dimension (but a "hide" one, where the card is
    off) it lacks the chosen one of. A strip's card can lack an "error" dimension's value its group doesn't have."""
    variants = sc["variants"]

    def has(d: dict[str, Any]) -> bool:
        return any(v["values"][d["key"]] == choice[d["key"]] for v in variants)

    out: Choice = {}
    for d in model["dimensions"]:
        out[d["key"]] = variants[0]["values"][d["key"]] if not has(d) and d["missing"] != "hide" else choice[d["key"]]
    # The card's first value must also go with the rest of the combination: take it from a variant that has the rest.
    for d in model["dimensions"]:
        if d["missing"] == "hide" or has(d):
            continue
        match = next(
            (
                v
                for v in variants
                if all(e["key"] == d["key"] or v["values"][e["key"]] == out[e["key"]] for e in model["dimensions"])
            ),
            None,
        )
        if match is not None:
            out[d["key"]] = match["values"][d["key"]]
    return out


def _card_off(model: dict[str, Any], sc: dict[str, Any], choice: Choice) -> bool:
    """Off for a choice: some "hide" dimension's chosen value isn't among the card's."""
    return any(
        d["missing"] == "hide" and not any(v["values"][d["key"]] == choice[d["key"]] for v in sc["variants"])
        for d in model["dimensions"]
    )


def _thumb_url(v: dict[str, Any]) -> str | None:
    return v["thumb"]["url"] if v["thumb"] else None


def _card(
    model: dict[str, Any],
    g: dict[str, Any],
    sc: dict[str, Any],
    choice: Choice,
    variants: list[dict[str, Any]],
    heading: str,
    caption: bool,
    fit: str,
    narrow: Choice | None = None,
) -> str:
    """One card: a link to its image for the choice (which hydrate() turns into the full-size view), the images, its
    title and caption."""
    imgs: list[list[dict[str, Any]]] = []
    for v in variants:
        same = next(
            (
                i
                for i in imgs
                if i[0]["url"] == v["url"] and i[0]["url2x"] == v["url2x"] and _thumb_url(i[0]) == _thumb_url(v)
            ),
            None,
        )
        if same is not None:
            same.append(v)
        else:
            imgs.append([v])
    combo = _card_combo(model, sc, choice)

    def holds(i: list[dict[str, Any]], c: Choice) -> bool:
        target = _combo_of(model, c)
        return any(_combo_of(model, v["values"]) == target for v in i)

    first = next((i for i in imgs if holds(i, combo)), imgs[0])
    themes = g["values"]["theme"]
    follows = "light" in themes and "dark" in themes

    def marks(c: Choice | None, i: list[dict[str, Any]]) -> str | None:
        if c is None:
            return None
        if not follows:
            return "" if holds(i, _card_combo(model, sc, c)) else None
        found = [t for t in ("light", "dark") if holds(i, _card_combo(model, sc, {**c, "theme": t}))]
        return " ".join(found) if found else None

    badge = model["newBadges"] is not None and sc["since"] is not None
    return (
        f'<li class="vg-card" data-vg-screen="{escape(sc["key"])}"'
        + (" data-vg-off" if _card_off(model, sc, choice) else "")
        + (" data-vg-narrow-off" if narrow is not None and _card_off(model, sc, narrow) else "")
        + (' data-vg-fit="contain"' if fit == "contain" else "")
        + (f' data-vg-since="{escape(sc["since"])}"' if badge else "")
        + ">"
        + f'<a class="vg-thumb" href="{escape(first[0]["url"])}" data-vg-open aria-label="{_fill(model["text"]["open"], "{title}", escape(sc["title"]))}">'
        + "".join(_image(model, g, sc["title"], i, marks(choice, i), marks(narrow, i)) for i in imgs)
        + "</a>"
        + (_badge(model, sc) if badge else "")
        + f'<{heading} class="vg-card-title">{escape(sc["title"])}</{heading}>'
        + (f'<p class="vg-caption">{escape(sc["caption"])}</p>' if caption and sc["caption"] is not None else "")
        + "</li>"
    )


def _badge(model: dict[str, Any], sc: dict[str, Any]) -> str:
    """The New badge: a link to the change in VisualCI when the screen has one, else a label."""
    if sc["change"] is None:
        return f'<span class="vg-new" hidden>{escape(model["text"]["new"])}</span>'
    label = _fill(model["text"]["change"], "{title}", escape(sc["title"]))
    return f'<a class="vg-new" href="{escape(sc["change"])}" aria-label="{label}" hidden>{escape(model["text"]["new"])}</a>'


def _image(
    model: dict[str, Any],
    g: dict[str, Any],
    title: str,
    i: list[dict[str, Any]],
    shown: str | None,
    narrow: str | None,
) -> str:
    """An image, for the combinations its variants are; its alt text names the values that differ within the group."""
    v = i[0]
    parts = [title]
    for d in model["dimensions"]:
        if len(g["values"][d["key"]]) < 2:
            continue
        parts.append(model["text"]["and"].join(x["label"] for x in d["values"] if any(w["values"][d["key"]] == x["key"] for w in i)))
    thumb = v["thumb"]
    return (
        f'<img class="vg-img" data-vg-for="{" ".join(_combo_of(model, w["values"]) for w in i)}"'
        + (f' data-vg-shown="{shown}"' if shown is not None else "")
        + (f' data-vg-narrow="{narrow}"' if narrow is not None else "")
        + f' src="{escape(thumb["url"] if thumb else v["url"])}"'
        + (f' data-src-full="{escape(v["url"])}"' if thumb else "")
        + (f' data-src-2x="{escape(v["url2x"])}"' if v["url2x"] else "")
        + _bytes_attrs(v)
        + (f' data-vg-color="{v["color"]}"' if v["color"] else "")
        + (f' data-vg-thumbhash="{v["thumbhash"]}"' if v["thumbhash"] else "")
        + f' width="{v["width"]}" height="{v["height"]}" alt="{escape(", ".join(parts))}" loading="lazy" decoding="async">'
    )


def _preload_attr(p: Any) -> str:
    """Preloading with the defaults needs no attribute; off, or with caps of the site's own, says so."""
    if p is None:
        return ""
    if p == "off":
        return ' data-vg-preload="off"'
    return f' data-vg-preload="fold={p["fold"]} count={p["count"]} bytes={p["bytes"]} parallel={p["parallel"]}"'


def _start_choice(model: dict[str, Any]) -> Choice:
    """The starting choice: the first group's first value of each dimension (the grid), or the first value any group
    has (the strip)."""
    out: Choice = {}
    for d in model["dimensions"]:
        if model["layout"] == "strip":
            out[d["key"]] = next(
                v["key"] for v in d["values"] if any(v["key"] in g["values"][d["key"]] for g in model["groups"])
            )
        else:
            out[d["key"]] = model["groups"][0]["values"][d["key"]][0]
    return out


def _group_choice(model: dict[str, Any], g: dict[str, Any], choice: Choice) -> Choice:
    """A group's start: the choice's value of each dimension when the group has it, else the group's first."""
    return {
        d["key"]: choice[d["key"]] if choice[d["key"]] in g["values"][d["key"]] else g["values"][d["key"]][0]
        for d in model["dimensions"]
    }


def _size_dimension(model: dict[str, Any]) -> dict[str, Any]:
    return next(d for d in model["dimensions"] if d["key"] == "size")


def _shape_of(model: dict[str, Any], size: str) -> str:
    return next(v for v in _size_dimension(model)["values"] if v["key"] == size)["shape"] or "landscape"


def _narrow_size(model: dict[str, Any]) -> str | None:
    """The size a narrow screen starts on: the last portrait size (sizes go from the widest down), if any."""
    sizes = [v["key"] for v in _size_dimension(model)["values"] if v["shape"] == "portrait"]
    return sizes[-1] if sizes else None


def _grid(model: dict[str, Any], gid: str, choice: Choice, gh: str, ch: str, out: list[str]) -> None:
    tabs = len(model["groups"]) > 1
    if tabs:
        out.append(f'<div class="vg-tabs" role="tablist" aria-label="{escape(model["label"])}">')
        for g in model["groups"]:
            on = g["slug"] == model["group"]
            ids = (
                f' id="{gid}-tab-{g["slug"]}" aria-controls="{gid}-panel-{g["slug"]}"'
                f' aria-selected="{"true" if on else "false"}" tabindex="{0 if on else -1}"'
            )
            if model["tabPaths"] is None:
                out.append(f'<button type="button" role="tab"{ids}>{escape(g["name"])}</button>')
            else:
                out.append(
                    f'<a role="tab" href="{escape(model["tabPaths"])}/{g["slug"]}"{ids}'
                    + ("" if g["pageTitle"] is None else f' data-vg-page-title="{escape(g["pageTitle"])}"')
                    + ("" if g["description"] is None else f' data-vg-page-description="{escape(g["description"])}"')
                    + f">{escape(g['name'])}</a>"
                )
        out.append("</div>")
    small = _narrow_size(model)
    for g in model["groups"]:
        start = _group_choice(model, g, choice)
        narrow = (
            {**start, "size": small}
            if small is not None and small in g["values"]["size"] and start["size"] != small
            else None
        )
        out.append(
            f'<div class="vg-panel" id="{gid}-panel-{g["slug"]}" data-vg-shape="{_shape_of(model, start["size"])}"'
            + (" data-vg-narrow" if narrow is not None else "")
            + (f' role="tabpanel" aria-labelledby="{gid}-tab-{g["slug"]}"' if tabs else "")
            + (" hidden" if g["slug"] != model["group"] else "")
            + ">"
        )
        controls = _switches(model, g["values"], f"panel-{g['slug']}", start, gid)
        out.append(
            f'<div class="vg-bar"><{gh} class="vg-group-title">{escape(g["title"])}</{gh}>'
            + (f'<div class="vg-controls">{controls}</div>' if controls else "")
            + "</div>"
        )
        out.append('<ul class="vg-grid">')
        out.extend(_card(model, g, sc, start, sc["variants"], ch, True, g["fit"], narrow) for sc in g["screens"])
        out.append("</ul>")
        out.append("</div>")
    if model["search"]:
        out.append(f'<p class="vg-empty" role="status" hidden>{escape(model["text"]["empty"])}</p>')


def _strip(model: dict[str, Any], gid: str, choice: Choice, ch: str, out: list[str]) -> None:
    out.append(f'<div class="vg-panel" id="{gid}-strip" data-vg-shape="{_shape_of(model, choice["size"])}">')
    out.append(
        '<div class="vg-strip"><button type="button" class="vg-icon vg-strip-prev" data-vg-scroll="-1"'
        f' aria-label="{escape(model["text"]["back"])}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M15 6l-6 6 6 6"/></svg></button>'
    )
    out.append('<ul class="vg-grid vg-track">')
    for g in model["groups"]:
        for sc in g["screens"]:
            if _card_off(model, sc, choice):
                continue
            combo = _card_combo(model, sc, choice)
            variants = [
                v
                for v in sc["variants"]
                if all(d["key"] == "theme" or v["values"][d["key"]] == combo[d["key"]] for d in model["dimensions"])
            ]
            out.append(_card(model, g, sc, choice, variants, ch, False, g["fit"]))
    out.append("</ul>")
    out.append(
        '<button type="button" class="vg-icon vg-strip-next" data-vg-scroll="1"'
        f' aria-label="{escape(model["text"]["forward"])}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M9 6l6 6-6 6"/></svg></button></div>'
    )
    out.append("</div>")


def _transition_attrs(model: dict[str, Any]) -> str:
    """The transition per device, as "mobile tablet desktop" lists, when it isn't the default."""
    kinds, ms = model["transition"], model["transitionDuration"]
    if all(kinds[d] == TRANSITION_DEFAULTS[d] and ms[d] == TRANSITION_MS[kinds[d]] for d in DEVICES):
        return ""
    return (
        f' data-vg-transition="{" ".join(kinds[d] for d in DEVICES)}"'
        f' data-vg-transition-ms="{" ".join(str(ms[d]) for d in DEVICES)}"'
    )


def render_model(model: dict[str, Any]) -> str:
    """The gallery's markup: one line per block, no indentation, "\\n" after each line."""
    gid = escape(model["id"])

    def h(offset: int) -> str:
        return f"h{min(model['headingLevel'] + offset, 6)}"

    below = 0 if model["title"] is None else 1
    out: list[str] = []
    choice = _start_choice(model)
    dims = " ".join(
        f'{d["key"]}:{d["missing"]}:{",".join(v["key"] for v in d["values"])}' for d in model["dimensions"]
    )
    portrait = " ".join(v["key"] for v in _size_dimension(model)["values"] if v["shape"] == "portrait")

    out.append(
        f'<section class="vg" data-vg data-vg-layout="{model["layout"]}" aria-label="{escape(model["label"])}" data-vg-dims="{dims}"'
        + (f' data-vg-portrait="{portrait}"' if portrait else "")
        + ("" if model["themeSwitch"] else ' data-vg-theme-source="page"')
        + _preload_attr(model["preload"])
        + (" data-vg-links" if model["deepLinks"] else "")
        + ("" if model["zoom"] else ' data-vg-zoom="off"')
        + ("" if model["wrap"] else ' data-vg-wrap="off"')
        + _transition_attrs(model)
        + (f' data-vg-new="{model["newBadges"]}"' if model["newBadges"] is not None else "")
        + ">"
    )
    if model["title"] is not None:
        out.append(f'<{h(0)} class="vg-title">{escape(model["title"])}</{h(0)}>')
    if model["versions"]:
        out.append(
            f'<div class="vg-versions" data-vg-options="{escape(model["versions"]["options"])}">'
            f"{_version_switch(model, gid)}</div>"
        )
    if model["search"]:
        words = escape(model["text"]["search"])
        out.append(
            f'<div class="vg-search"><input type="search" class="vg-search-input" id="{gid}-search"'
            f' aria-label="{words}" placeholder="{words}" autocomplete="off"></div>'
        )
    if model["layout"] == "strip":
        _strip(model, gid, choice, h(below), out)
    else:
        _grid(model, gid, choice, h(below), h(below + 1), out)

    if model["seeAll"]:
        out.append(
            f'<p class="vg-see-all"><a href="{escape(model["seeAll"]["href"])}">{escape(model["seeAll"]["text"])}</a></p>'
        )
    if model["credit"]:
        out.append(f'<p class="vg-credit">{_fill(model["text"]["credit"], "{link}", _LINK)}</p>')
    box_switches = ""
    if model["layout"] == "grid":
        every: dict[str, list[str]] = {}
        firsts: Choice = {}
        for d in model["dimensions"]:
            every[d["key"]] = [
                v["key"] for v in d["values"] if any(v["key"] in g["values"][d["key"]] for g in model["groups"])
            ]
            firsts[d["key"]] = every[d["key"]][0]
        box_switches = _switches(model, every, "box", firsts, gid)
    out.append(f'<dialog class="vg-box" aria-labelledby="{gid}-box-title">')
    out.append(
        f'<div class="vg-box-bar"><{h(below)} class="vg-box-title" id="{gid}-box-title"></{h(below)}>'
        + '<div class="vg-controls">'
        + box_switches
        + f'<button type="button" class="vg-icon" data-vg-step="-1" aria-label="{escape(model["text"]["previous"])}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M15 6l-6 6 6 6"/></svg></button>'
        + f'<button type="button" class="vg-icon" data-vg-step="1" aria-label="{escape(model["text"]["next"])}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M9 6l6 6-6 6"/></svg></button>'
        + "</div>"
        + f'<button type="button" class="vg-icon" data-vg-close aria-label="{escape(model["text"]["close"])}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M6 6l12 12M18 6 6 18"/></svg></button>'
        + "</div>"
    )
    out.append('<div class="vg-box-view"></div>')
    out.append("</dialog>")
    out.append("</section>")
    return "\n".join(out) + "\n"
