"""The gallery's HTML from its model: the markup every renderer emits byte for byte (contract/SPEC.md, "The markup"),
a line-for-line port of the JS library's render.ts."""

from __future__ import annotations

from typing import Any

SIZE_LABEL = {"desktop": "Desktop", "phone": "Phone"}


def escape(s: str) -> str:
    """& < > " ' as entities: the only escaping the contract allows, so every language's output is the same."""
    return (
        s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;").replace("'", "&#39;")
    )


def _theme_switch() -> str:
    return (
        '<div class="vg-seg" role="group" aria-label="Theme">'
        '<button type="button" data-vg-set-theme="light" aria-pressed="false">Light</button>'
        '<button type="button" data-vg-set-theme="dark" aria-pressed="false">Dark</button>'
        "</div>"
    )


def _size_switch(sizes: list[str], extra: str = "") -> str:
    buttons = "".join(
        f'<button type="button" data-vg-set-size="{s}" aria-pressed="false">{SIZE_LABEL[s]}</button>' for s in sizes
    )
    return f'<div class="vg-seg{extra}" role="group" aria-label="Screen size">{buttons}</div>'


def _image(title: str, v: dict[str, Any], themes: list[str]) -> str:
    alt = f"{title}, {SIZE_LABEL[v['size']].lower()}, {' and '.join(themes)}"
    return (
        f'<img class="vg-img" data-vg-size="{v["size"]}" data-vg-theme="{" ".join(themes)}" src="{escape(v["url"])}"'
        + (f' data-src-2x="{escape(v["url2x"])}"' if v["url2x"] else "")
        + f' width="{v["width"]}" height="{v["height"]}" alt="{escape(alt)}" loading="lazy" decoding="async">'
    )


def _card(sc: dict[str, Any], sizes: list[str], heading: str, caption: bool, fit: str) -> str:
    imgs: list[str] = []
    shown: list[str] = []
    first = None
    for size in sizes:
        at = [v for v in sc["variants"] if v["size"] == size]
        if not at:
            continue
        shown.append(size)
        first = first or at[0]
        # Every size has both themes (the model refuses a screen without); the same image for both is shown once.
        if at[0]["url"] == at[1]["url"] and at[0]["url2x"] == at[1]["url2x"]:
            imgs.append(_image(sc["title"], at[0], ["light", "dark"]))
        else:
            imgs.extend(_image(sc["title"], v, [v["theme"]]) for v in at)
    assert first is not None
    return (
        f'<li class="vg-card" data-vg-screen="{escape(sc["key"])}" data-vg-sizes="{" ".join(shown)}"'
        + (' data-vg-fit="contain"' if fit == "contain" else "")
        + ">"
        + f'<a class="vg-thumb" href="{escape(first["url"])}" data-vg-open aria-label="{escape(sc["title"])}: view full size">'
        + "".join(imgs)
        + "</a>"
        + f'<{heading} class="vg-card-title">{escape(sc["title"])}</{heading}>'
        + (f'<p class="vg-caption">{escape(sc["caption"])}</p>' if caption and sc["caption"] is not None else "")
        + "</li>"
    )


def _strip_size(model: dict[str, Any]) -> str:
    """Every screen of every group at one size (desktop when any group has it) in one row."""
    return "desktop" if any("desktop" in g["sizes"] for g in model["groups"]) else "phone"


def _grid(model: dict[str, Any], gid: str, gh: str, ch: str, out: list[str]) -> None:
    tabs = len(model["groups"]) > 1
    if tabs:
        out.append(f'<div class="vg-tabs" role="tablist" aria-label="{escape(model["label"])}">')
        for i, g in enumerate(model["groups"]):
            out.append(
                f'<button type="button" role="tab" id="{gid}-tab-{g["slug"]}" aria-controls="{gid}-panel-{g["slug"]}"'
                f' aria-selected="{"true" if i == 0 else "false"}" tabindex="{0 if i == 0 else -1}">{escape(g["name"])}</button>'
            )
        out.append("</div>")
    for i, g in enumerate(model["groups"]):
        out.append(
            f'<div class="vg-panel" id="{gid}-panel-{g["slug"]}" data-vg-sizes="{" ".join(g["sizes"])}"'
            + (f' role="tabpanel" aria-labelledby="{gid}-tab-{g["slug"]}"' if tabs else "")
            + (" hidden" if i > 0 else "")
            + ">"
        )
        controls = (_theme_switch() if model["themeSwitch"] else "") + (
            _size_switch(g["sizes"]) if len(g["sizes"]) > 1 else ""
        )
        out.append(
            f'<div class="vg-bar"><{gh} class="vg-group-title">{escape(g["title"])}</{gh}>'
            + (f'<div class="vg-controls">{controls}</div>' if controls else "")
            + "</div>"
        )
        out.append('<ul class="vg-grid">')
        out.extend(_card(sc, g["sizes"], ch, True, g["fit"]) for sc in g["screens"])
        out.append("</ul>")
        out.append("</div>")


def _strip(model: dict[str, Any], gid: str, ch: str, out: list[str]) -> None:
    size = _strip_size(model)
    out.append(f'<div class="vg-panel" id="{gid}-strip" data-vg-sizes="{size}">')
    out.append(
        '<div class="vg-strip"><button type="button" class="vg-icon vg-strip-prev" data-vg-scroll="-1" aria-label="Scroll back">‹</button>'
    )
    out.append('<ul class="vg-grid vg-track">')
    for g in model["groups"]:
        for sc in g["screens"]:
            if any(v["size"] == size for v in sc["variants"]):
                out.append(_card(sc, [size], ch, False, g["fit"]))
    out.append("</ul>")
    out.append('<button type="button" class="vg-icon vg-strip-next" data-vg-scroll="1" aria-label="Scroll forward">›</button></div>')
    out.append("</div>")


def render_model(model: dict[str, Any]) -> str:
    """The gallery's markup: one line per block, no indentation, "\\n" after each line."""
    gid = escape(model["id"])

    def h(offset: int) -> str:
        return f"h{min(model['headingLevel'] + offset, 6)}"

    below = 0 if model["title"] is None else 1
    out: list[str] = []

    # The size shown before the script runs: the first panel's (only it shows without the script).
    size = _strip_size(model) if model["layout"] == "strip" else model["groups"][0]["sizes"][0]
    out.append(
        f'<section class="vg" data-vg data-vg-layout="{model["layout"]}" aria-label="{escape(model["label"])}" data-vg-size="{size}"'
        + ("" if model["themeSwitch"] else ' data-vg-theme-source="page"')
        + ">"
    )
    if model["title"] is not None:
        out.append(f'<{h(0)} class="vg-title">{escape(model["title"])}</{h(0)}>')
    if model["layout"] == "strip":
        _strip(model, gid, h(below), out)
    else:
        _grid(model, gid, h(below), h(below + 1), out)

    if model["seeAll"]:
        out.append(
            f'<p class="vg-see-all"><a href="{escape(model["seeAll"]["href"])}">{escape(model["seeAll"]["text"])}</a></p>'
        )
    if model["credit"]:
        out.append('<p class="vg-credit">Screenshot Gallery Powered by <a href="https://visualci.com">VisualCI.com</a></p>')
    out.append(f'<dialog class="vg-box" aria-labelledby="{gid}-box-title">')
    out.append(
        f'<div class="vg-box-bar"><{h(below)} class="vg-box-title" id="{gid}-box-title"></{h(below)}>'
        + '<div class="vg-controls">'
        + (_theme_switch() if model["themeSwitch"] else "")
        + (_size_switch(["desktop", "phone"], " vg-box-sizes") if model["layout"] == "grid" else "")
        + '<button type="button" class="vg-icon" data-vg-step="-1" aria-label="Previous screen">‹</button>'
        + '<button type="button" class="vg-icon" data-vg-step="1" aria-label="Next screen">›</button>'
        + '<button type="button" class="vg-icon" data-vg-close aria-label="Close">×</button>'
        + "</div></div>"
    )
    out.append('<div class="vg-box-view"></div>')
    out.append("</dialog>")
    out.append("</section>")
    return "\n".join(out) + "\n"
