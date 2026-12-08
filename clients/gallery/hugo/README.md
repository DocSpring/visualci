# visualci-gallery for Hugo

A Hugo module that renders a VisualCI [public gallery](https://visualci.com/docs/gallery/) into a page when the site
builds: a `{{< visualci-gallery >}}` shortcode for content and a `visualci-gallery.html` partial for layouts. The markup
is the [gallery contract's](../contract/SPEC.md), byte for byte what the other renderers give, and the JS library's
script and stylesheet (this module's version, from jsDelivr when the site builds, published with the site and
fingerprinted) bring it to life. A manifest that can't be read, or has nothing to show, and invalid options fail the
build. Needs Hugo 0.146 or later.

For one screenshot, in the reader's light or dark mode, `{{< visualci-screenshot screen="overview" ... >}}` and the
`visualci-screenshot.html` partial ([One screenshot](https://visualci.com/docs/gallery/screenshot/)).

```sh
hugo mod get github.com/DocSpring/visualci/clients/gallery/hugo@v0.10.0
```

```toml
# hugo.toml
[module]
  [[module.imports]]
    path = "github.com/DocSpring/visualci/clients/gallery/hugo"
```

```md
{{< visualci-gallery manifest="https://app.visualci.com/g/acme/web/gallery.json" />}}
```

Options take the contract's spelling (`headingLevel`, `groupOrder`, `themeSwitch`, `seeAll`, `deepLinks`,
`newBadges`, `versions`, ...). With `versions=true` the gallery has a Version switch when the project reports releases
([Versions](https://visualci.com/docs/gallery/versions/)), and `ref` (a version's label or key) shows one release's
gallery, for a page that always shows it, such as versioned docs:

```md
{{< visualci-gallery manifest="https://app.visualci.com/g/acme/web/gallery.json" ref="v2.0.0" />}}
```

The guide: https://visualci.com/docs/gallery/hugo/. The example site is [`examples/site`](examples/site).

## How it's built

Hugo can't run code of its own, so the renderer is Go templates: `layouts/_partials/visualci-gallery/model.html` and
`render.html` are line-for-line ports of the Python package's `_model.py` and `_render.py`, with helpers beside them.
Go templates have no exceptions, so each step returns an error message and the next runs only when there's none.
Hugo's `sort` compares strings by locale, `lt` compares strings that parse as numbers as numbers before Hugo 0.156,
and `merge` matches keys case-insensitively, so the templates sort with their own comparison (`ordered.html`, by code
point) and keep maps keyed by screen or group names in scratch maps.

`tests/run.sh` builds `tests/`, a site whose page checks every fixture in `../contract` (the model as data, the HTML
byte for byte), every manifest in `errors/` and option in `option-errors/`, and the helpers; a mismatch fails the
build. CI runs it on Hugo 0.146.0 and on `mise.toml`'s version, and `scripts/screenshots/gallery-frameworks.mjs`
builds the example site and checks it in a browser.

Releasing: `layouts/_partials/visualci-gallery/version.html` is bumped with the other packages, and the module is
tagged `clients/gallery/hugo/v<version>` (`../README.md`, "Releasing").
