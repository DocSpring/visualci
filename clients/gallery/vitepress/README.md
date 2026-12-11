# @visualci-com/gallery-vitepress

A VitePress (Vite and Vue) plugin and component for a screenshots page from a VisualCI
[public gallery](https://visualci.com/docs/gallery/) manifest. The plugin reads each manifest when the site builds; the
component renders the [gallery contract](../contract/SPEC.md)'s markup into the page, and `@visualci-com/gallery` hydrates
it in the browser.

The guide: https://visualci.com/docs/gallery/vitepress/

```ts
// .vitepress/config.ts
import { visualciGallery } from "@visualci-com/gallery-vitepress";
export default defineConfig({ vite: { plugins: [visualciGallery({ manifests: ["https://app.visualci.com/g/acme/web/gallery.json"] })] } });

// .vitepress/theme/index.ts
import DefaultTheme from "vitepress/theme";
import { enhanceApp } from "@visualci-com/gallery-vitepress/theme";
export default { extends: DefaultTheme, enhanceApp };
```

```md
<Gallery manifest="https://app.visualci.com/g/acme/web/gallery.json" :title="null" />
```

Every attribute but `manifest` is a gallery option, passed through as it is (`heading-level` or `headingLevel`).
`enhanceApp` registers `<Gallery>` and keeps `<html data-theme>` in step with VitePress's dark mode. The component
(`@visualci-com/gallery-vitepress/Gallery`) brings the stylesheet. A manifest that can't be read fails the build,
and so does a page whose gallery has nothing to show.

The theme registers `<Screenshot>` too (`@visualci-com/gallery-vitepress/Screenshot`), for one screenshot in the reader's
light or dark mode: `<Screenshot manifest="https://app.visualci.com/g/acme/web/gallery.json" screen="overview" link />`. See
[One screenshot](https://visualci.com/docs/gallery/screenshot/).

## Development

`pnpm build && pnpm test` (after `pnpm install` in `clients/gallery`). The tests check the contract's golden fixtures,
Vue's hydration of them, and build `examples/site` with `vitepress build`.
