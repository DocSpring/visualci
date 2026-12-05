# visualci-astro-gallery

An Astro component for a screenshots page from a VisualCI [public gallery](https://visualci.com/docs/gallery/)
manifest. It fetches the manifest when the site builds, renders the [gallery contract](../contract/SPEC.md)'s markup,
and ships `visualci-gallery`'s stylesheet and the script that hydrates it (tabs, theme and size switches, the
full-size view). A manifest that can't be read, or that has nothing to show, fails the build.

The guide: https://visualci.com/docs/gallery/astro/

```astro
---
import Gallery from "visualci-astro-gallery";
---
<Gallery
  manifest="https://app.visualci.com/g/acme/web.json"
  title={null}
  screens={{ overview: { title: "Overview", caption: "Everything at a glance." } }}
  order={["overview"]}
/>
```

The props are `visualci-gallery`'s options (`title`, `headingLevel`, `id`, `screens`, `order`, `groups`,
`groupOrder`, `credit`, `layout`, `themeSwitch`, `seeAll`) and `load()`'s (`manifest`, `timeout`, `attempts`,
`fetch`). Give the gallery your site's look with the `--vg-*` CSS variables on `.vg`. `:root .vg` outranks the
component's stylesheet whichever loads first (Astro orders stylesheets by import order):

```css
:root .vg {
  --vg-ink: var(--color-ink);
  --vg-muted: var(--color-muted);
  --vg-paper: var(--color-paper);
  --vg-paper-2: var(--color-paper-2);
  --vg-rule: var(--color-rule);
  --vg-accent: var(--color-accent);
}
```
