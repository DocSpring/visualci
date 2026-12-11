# @visualci-com/gallery-docusaurus

A Docusaurus plugin and component for a screenshots page from a VisualCI
[public gallery](https://visualci.com/docs/gallery/) manifest. The plugin reads each manifest when the site builds; the
component renders the [gallery contract](../contract/SPEC.md)'s markup into the page, and `@visualci-com/gallery` hydrates
it in the browser.

The guide: https://visualci.com/docs/gallery/docusaurus/

```js
// docusaurus.config.js
plugins: [["@visualci-com/gallery-docusaurus", { manifests: ["https://app.visualci.com/g/acme/web/gallery.json"] }]],
```

```mdx
import Gallery from "@visualci-com/gallery-docusaurus/Gallery";

<Gallery manifest="https://app.visualci.com/g/acme/web/gallery.json" title={null} />
```

The component's props are the library's options, passed through as they are. The plugin takes `manifests`, `timeout`
and `attempts`, and adds the stylesheet to every page. A manifest that can't be read fails
the build, and so does a page whose gallery has nothing to show.

`@visualci-com/gallery-docusaurus/Screenshot` shows one screenshot from a manifest the plugin reads, in the reader's light
or dark mode: `<Screenshot manifest="https://app.visualci.com/g/acme/web/gallery.json" screen="overview" link />`. See
[One screenshot](https://visualci.com/docs/gallery/screenshot/).

## Development

`pnpm build && pnpm test` (after `pnpm install` in `clients/gallery`). The tests check the plugin and build
`examples/site` with `docusaurus build`.
