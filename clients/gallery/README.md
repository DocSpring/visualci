# Gallery

A screenshots page for any site, from a VisualCI [public gallery](https://visualci.com/docs/gallery/) manifest: tabs
per group, light and dark, desktop and phone, a full-size view, keyboard support, and each site's own look through CSS
variables.

- [`contract/`](contract/SPEC.md): how a manifest becomes a gallery (pairing, defaults, the exact HTML) and the golden
  fixtures every renderer's tests check.
- [`js/`](js/README.md): `visualci-gallery`, the browser library and reference renderer.
- [`astro/`](astro/README.md): `@visualci-com/gallery-astro`, rendered when the site builds and hydrated by the library.
- [`react/`](react/README.md): `@visualci-com/gallery-react`, a server component for Next.js's app router and a client
  component that hydrates HTML rendered anywhere.
- [`docusaurus/`](docusaurus/README.md): `@visualci-com/gallery-docusaurus`, a plugin that reads the manifests when the
  site builds and an MDX component.
- [`vitepress/`](vitepress/README.md): `@visualci-com/gallery-vitepress`, a Vite plugin and a Vue component.
- [`ruby/`](ruby/README.md): the `visualci-gallery` gem, with a Rails helper and the library's files for the asset
  pipeline.
- [`python/`](python/README.md): the `visualci-gallery` package, standard library only, with the library's files for
  Django's static files and an MkDocs plugin.
- [`rust/`](rust/README.md): the `visualci-gallery` crate, from plain Rust or an Askama template.
- [`hugo/`](hugo/README.md): the Hugo module, a shortcode and a partial in Go templates.

The JS packages and their example sites are a pnpm workspace: `pnpm install && pnpm build && pnpm test` here. Each
integration's example site is also built and checked in a browser by `scripts/screenshots/gallery-frameworks.mjs`.

## Releasing

Every package ships the same version, because the server renderers' HTML must match the script that hydrates it.

1. In one pull request:
   - run `pnpm bump-version <version>` from `clients/gallery`. It does the next two steps, lockfiles
     included, runs `scripts/check-versions.mjs`, and lists the lines it changed for a read. By hand, that's:
   - bump the version in `js/package.json`, `astro/package.json`, `react/package.json`,
     `docusaurus/package.json`, `vitepress/package.json`, `ruby/lib/visualci/gallery/version.rb`,
     `python/pyproject.toml`, `rust/Cargo.toml` and `hugo/layouts/_partials/visualci-gallery/version.html` (with the `visualci-gallery` entries in `rust/Cargo.lock` and
     `rust/examples/loco/Cargo.lock`, and in the Ruby examples' `Gemfile*.lock` both the path gem's line and its `(~> version)!` requirement);
   - change the pinned versions in the examples, their tests and `frontend/content/docs/gallery/` (`grep -rn` the old
     version);
   - add a changelog entry.

   `pnpm test` starts with `scripts/check-versions.mjs`, which fails unless every package is at the same version and
   each framework package depends on the gallery's packages with `workspace:*` (published as that exact version).
2. After it merges, tag the merge commit `gallery-js-v<version>`, `gallery-ruby-v<version>`,
   `gallery-python-v<version>` and `gallery-rust-v<version>`. **Push the tags one at a time.** GitHub starts no
   workflow for a push of more than three tags. If one didn't start, run it on its tag:
   `gh workflow run release-gallery-npm.yml --ref gallery-js-v<version>` (likewise `-gem`, `-python`, `-crate`).
   Then tag it `clients/gallery/hugo/v<version>` for the Hugo module: Go's module proxy reads the tag, with no
   workflow.
3. Check each registry. npm stages a new version for a few minutes before `latest` moves to it.

The npm packages are under the `@visualci-com` scope from 0.11.0 (`@visualci-com/gallery`, `-react`, `-docusaurus`,
`-vitepress`, `-astro`). An owner of the npm organization published each one's first version by hand, then added this
repository's `release-gallery-npm.yml` as its trusted publisher. The unscoped `visualci-gallery*` packages are deprecated
and point at them. The crate, the gem and the Python package keep the name `visualci-gallery`.

A new npm package needs the same: publish its first version by hand, then add the trusted publisher. npm's web form
asks for a new one-time password on every change, and under "Allowed actions" it allows only `npm stage publish` unless
"Allow npm publish" is ticked: tick it, since the workflow runs `npm publish`. The CLI is quicker:
`npm trust github <package> --repo DocSpring/visualci --file release-gallery-npm.yml --allow-publish`, then
`npm access set mfa=publish <package>` (two-factor authentication required, tokens refused).
