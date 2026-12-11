# @visualci-com/gallery-astro

An Astro component for a screenshots page from a VisualCI [public gallery](https://visualci.com/docs/gallery/)
manifest. It fetches the manifest when the site builds, renders the [gallery contract](../contract/SPEC.md)'s markup,
and ships `@visualci-com/gallery`'s stylesheet and the script that hydrates it (tabs, theme and size switches, the
full-size view). A manifest that can't be read, or that has nothing to show, fails the build.

The guide: https://visualci.com/docs/gallery/astro/

```astro
---
import Gallery from "@visualci-com/gallery-astro";
---
<Gallery
  manifest="https://app.visualci.com/g/acme/web/gallery.json"
  title={null}
  screens={{ overview: { title: "Overview", caption: "Everything at a glance." } }}
  order={["overview"]}
/>
```

The props are `@visualci-com/gallery`'s options (`title`, `headingLevel`, `id`, `screens`, `order`, `groups`,
`groupOrder`, `credit`, `layout`, `themeSwitch`, `seeAll`, `preload`, `deepLinks`, `text`, `search`, `zoom`, `wrap`, `transition`, `transitionDuration`, `newBadges`) and `load()`'s (`manifest`, `timeout`, `attempts`,
`fetch`). `<Screenshot manifest="…" screen="overview" link />` (`import { Screenshot } from "@visualci-com/gallery-astro"`)
shows one screenshot in the reader's light or dark mode ([One screenshot](https://visualci.com/docs/gallery/screenshot/)).
Give the gallery your site's look with the `--vg-*` CSS variables, set on `.vg` or any element around it.
They win over the component's defaults in any stylesheet order:

```css
.vg {
  --vg-ink: var(--color-ink);
  --vg-muted: var(--color-muted);
  --vg-paper: var(--color-paper);
  --vg-paper-2: var(--color-paper-2);
  --vg-rule: var(--color-rule);
  --vg-accent: var(--color-accent);
}
```
