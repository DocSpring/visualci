# visualci-gallery (Python)

A screenshots page from a VisualCI [public gallery](https://visualci.com/docs/gallery/) manifest, rendered in Python as
the [gallery contract](https://github.com/DocSpring/visualci/blob/main/clients/gallery/contract/SPEC.md)'s markup. The
markup is byte for byte what the `visualci-gallery` JS library renders, so the library's script hydrates it: tabs,
light and dark, desktop and phone, and the full-size view. No dependencies beyond the standard library.

[The Python guide](https://visualci.com/docs/gallery/python/) shows it in Django, Flask and a Jinja build script.

```python
from visualci_gallery import fetch, render

manifest = fetch("https://app.visualci.com/g/acme/web.json")  # raises GalleryError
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

## Options

Keyword arguments, the contract's options in Python spelling: `title` (default "Screenshots"; `None` for no heading),
`heading_level`, `id`, `screens`, `order`, `groups` (such as `{"Mac approver": {"size": "desktop", "fit": "contain"}}`
for an app's windows), `group_order`, `credit`, `layout` (`"grid"` or `"strip"`), `theme_switch`, `see_all`,
`preload` (`False` turns predictive preloading off; `{"count": 100, "bytes": 20_000_000}` sets its caps, any of
`fold`, `count`, `bytes` and `parallel`, the rest keeping their defaults).

## Development

`PYTHONPATH=src python -m unittest discover -s tests` checks the contract's golden fixtures. `bin/assets` copies the JS
library's build into the package before `python -m build`.

The guide's example apps (`examples/`) run with Django, Flask and Jinja2 installed, after `bin/assets`:
`pip install -r examples/requirements.txt`, then `PYTHONPATH=src python -W error -m unittest discover -s examples/tests`.
