# Gallery

A screenshots page for any site, from a VisualCI [public gallery](https://visualci.com/docs/gallery/) manifest: tabs
per group, light and dark, desktop and phone, a full-size view, keyboard support, and each site's own look through CSS
variables.

- [`contract/`](contract/SPEC.md): how a manifest becomes a gallery (pairing, defaults, the exact HTML) and the golden
  fixtures every renderer's tests check.
- [`js/`](js/README.md): `visualci-gallery`, the browser library and reference renderer.
- [`astro/`](astro/README.md): `visualci-astro-gallery`, rendered when the site builds and hydrated by the library.
- [`ruby/`](ruby/README.md): the `visualci-gallery` gem, with a Rails helper and the library's files for the asset
  pipeline.

A pnpm workspace: `pnpm install && pnpm build && pnpm test` here. Coming: the Python package and the Rust crate, each
emitting the contract's markup for the JS library to hydrate.
