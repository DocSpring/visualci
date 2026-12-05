# visualci-gallery

A screenshots page from a VisualCI [public gallery](https://visualci.com/docs/gallery/) manifest. No framework, no
dependencies. The markup is the [gallery contract](../contract/SPEC.md), so a page a server rendered (the Astro
component, the Ruby gem, the Python package) hydrates the same way.

The guide, with a script tag, a bundler and rendering at build time: https://visualci.com/docs/gallery/js/

## In the browser

```html
<link rel="stylesheet" href="visualci-gallery/gallery.css">
<div id="screenshots"></div>
<script type="module">
  import { mount } from "visualci-gallery";
  mount(document.getElementById("screenshots"), {
    manifest: "https://app.visualci.com/g/acme/web.json",
    screens: { overview: { title: "Overview", caption: "Everything at a glance." } },
    order: ["overview"],
  });
</script>
```

On markup a server rendered, call `hydrate(element)` instead. Without a bundler, `dist/gallery.iife.js` (ES5, one
file) sets `window.VisualCIGallery` with the same functions.

## At build time

```ts
import { load, render } from "visualci-gallery/render";

const html = render(await load({ manifest: "https://app.visualci.com/g/acme/web.json", title: "Screenshots" }));
```

`load` throws when the manifest can't be read or has nothing to show, so the build fails instead of shipping an empty
page.

## Options

`title` (default "Screenshots"; `null` for no heading), `headingLevel` (2), `id` ("vg", for two galleries on one
page), `screens` (`{key: {title, caption}}`), `order` (screen keys), `groups` (`{name: {title, size, fit}}`: `size` for shots whose names give no width, `fit: "contain"` to show a group whole, such as an app's windows), `groupOrder`,
`credit` (true), `layout` ("grid", or "strip": one row that scrolls sideways), `themeSwitch` (true; false follows
`<html data-theme>`), `seeAll` (`{href, text}`). `load` and `mount` also take `manifest`, `timeout`, `attempts` and
`fetch`. [SPEC.md](../contract/SPEC.md) has the details, including how screenshot names pair
(`<screen>-<light|dark>[-<width>]` or `<screen>/<width>-<light|dark>`).

## Styling

`gallery.css` is the default look. Set the `--vg-*` variables (`--vg-ink`, `--vg-muted`, `--vg-paper`,
`--vg-paper-2`, `--vg-rule`, `--vg-accent`, the radii, `--vg-shadow`, sizes and type) on `.vg` to match your site, in
a rule that outranks `gallery.css`'s own `.vg` (`:root .vg`, or `.vg` in a stylesheet that loads after it). On an
ancestor they're overridden by the defaults on `.vg`.

## Development

`pnpm build && pnpm test` (after `pnpm install` in `clients/gallery`, the workspace). The tests check the contract's golden fixtures; `UPDATE_GOLDEN=1 pnpm test` rewrites them
(review the diff).
