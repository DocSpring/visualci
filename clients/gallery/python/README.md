# visualci-gallery (Python)

A screenshots page from a VisualCI [public gallery](https://visualci.com/docs/gallery/) manifest, rendered in Python as
the [gallery contract](https://github.com/DocSpring/visualci/blob/main/clients/gallery/contract/SPEC.md)'s markup. The
markup is byte for byte what the `visualci-gallery` JS library renders, so the library's script hydrates it: tabs,
light and dark, desktop and phone, and the full-size view. No dependencies beyond the standard library.

[The Python guide](https://visualci.com/docs/gallery/python/) shows it in Django, Flask and a Jinja build script.

```python
from visualci_gallery import fetch, render

manifest = fetch("https://app.visualci.com/g/acme/web/gallery.json")  # raises GalleryError
html = render(manifest, title=None, layout="strip", theme_switch=False,
              screens={"screenshots/templates": {"title": "Templates"}},
              see_all={"href": "/screenshots"})
```

`fetch` raises `GalleryError` when the manifest can't be read. `render` raises it when the manifest has nothing to
show or the options are invalid. There's no fallback: a site fetches the manifest when it builds and fails the build
if it can't, then renders from that copy.

## The script and stylesheet

The package carries the library's ES5 build and stylesheet in `static/visualci_gallery/`. With `visualci_gallery` in
Django's `INSTALLED_APPS`:

```django
{% load static %}
<link rel="stylesheet" href="{% static 'visualci_gallery/visualci_gallery.css' %}">
{{ gallery_html|safe }}
<script src="{% static 'visualci_gallery/visualci_gallery.js' %}"></script>
<script>document.querySelectorAll("[data-vg]").forEach(function (el) { VisualCIGallery.hydrate(el); });</script>
```

Elsewhere, `visualci_gallery.static_dir()` is that folder, so you can copy it into your static files. In Jinja, mark
the HTML safe with `markupsafe.Markup(html)`. The stylesheet is styled through `--vg-*` CSS variables.

## MkDocs

With `pip install "visualci-gallery[mkdocs]"`, add `visualci-gallery` to `plugins` in `mkdocs.yml`, and a fenced
block becomes the gallery when the site builds:

````md
```visualci-gallery
manifest: https://app.visualci.com/g/acme/web/gallery.json
title: null
screens:
  overview: {title: Overview, caption: Everything at a glance.}
```
````

The block is YAML: `manifest`, then the options below. The plugin adds the stylesheet and script to the site and
hydrates each gallery, after Material's instant navigation too. A manifest that can't be read fails the build. [The
MkDocs guide](https://visualci.com/docs/gallery/mkdocs/) has the rest.

## Options

Keyword arguments, the contract's options in Python spelling: `title` (default `text["label"]`, "Screenshots"; `None` for no heading),
`heading_level`, `id`, `dimensions` (the ways a screen's shots differ, over the built-in theme and size: such as
`[{"key": "lang", "label": "Language", "values": [{"key": "en", "label": "English"}, {"key": "fr"}]}]`, so
`home-dark-fr` is the dark French shot of `home`), `screens`, `order`, `groups` (such as `{"Mac approver": {"size": "desktop", "fit": "contain"}}`
for an app's windows), `group_order`, `credit`, `layout` (`"grid"` or `"strip"`), `theme_switch`, `see_all`,
`preload` (`False` turns predictive preloading off; `{"count": 100, "bytes": 20_000_000}` sets its caps, any of
`fold`, `count`, `bytes` and `parallel`, the rest keeping their defaults), `deep_links` (`True`: the URL's hash names
the shown tab, screen and values, so a link opens them), `text` (the gallery's own words, for another language: any of
`label`, `open`, `previous`, `next`, `close`, `back`, `forward`, `credit`, `and`, `search`, `empty`, `new`, `change`, `version` and `latest`, such as
`{"close": "Fermer"}`; `visualci_gallery.TEXT_DEFAULTS` has the defaults), `search` (the grid's search box, which
filters the cards by title and caption across tabs: a number, default 40, shows it once the gallery has that many
screens; `True`, always; `False`, never), `zoom` (default `True`: zoom in the full-size view by pinch, ctrl-wheel,
double-click and the `+` and `-` keys; `False` turns it off), `wrap` (default `True`: previous and next in the full-size view go round from the last screen
to the first; `False` stops them at the ends), `transition` (how the full-size view goes to the next picture:
`"none"`, `"slide"` or `"crossfade"`, or a dict of any of `mobile`, `tablet` and `desktop`; default slide on phones and
tablets, none on desktop), `transition_duration` (milliseconds from 0 to 5000, or a dict by device; default 250 for
slide, 150 for crossfade), `new_badges` (a New badge on each screen whose
picture changed in the last so many days: `True` for 30, or a whole number from 1 to 3650; default `False`) and
`versions` (default `False`: `True` shows a Version switch over the grid when the project reports
[versions](https://visualci.com/docs/gallery/versions/)).

`fetch` also takes `ref`, a version's label or key (`fetch(url, ref="v2.0.0")`): it reads that release's manifest in
place of the main one, for a page that always shows that release. `manifest_url(url, ref)` gives the URL it reads, and
raises `GalleryError` for a ref no version can have. The MkDocs plugin takes `ref` in a block and as a plugin option.

## One screenshot

`screenshot(manifest, screen="overview")` returns one screenshot as HTML, an `<img>` or a `<picture>` with the dark shot, and the
Markdown function a README's form ([One screenshot](https://visualci.com/docs/gallery/screenshot/)).

## Development

`PYTHONPATH=src python -m unittest discover -s tests` checks the contract's golden fixtures. `bin/assets` copies the JS
library's build into the package before `python -m build`.

The guides' example apps (`examples/`) run with Django, Flask, Jinja2 and MkDocs installed, after `bin/assets`:
`pip install -r examples/requirements.txt -e .`, then `PYTHONPATH=src python -W error -m unittest discover -s examples/tests`.
