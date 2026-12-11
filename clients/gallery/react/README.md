# @visualci-com/gallery-react

React components for a screenshots page from a VisualCI [public gallery](https://visualci.com/docs/gallery/)
manifest. In Next.js's app router, `<Gallery>` is a server component: it reads the manifest and renders the
[gallery contract](../contract/SPEC.md)'s markup on the server, and `@visualci-com/gallery` hydrates it in the browser.

The guide: https://visualci.com/docs/gallery/react/

```tsx
// app/screenshots/page.tsx
import { Gallery } from "@visualci-com/gallery-react";

export default function Screenshots() {
  return <Gallery manifest="https://app.visualci.com/g/acme/web/gallery.json" title={null} />;
}
```

Import the stylesheet once, in the root layout: `import "@visualci-com/gallery/gallery.css"`. The props are the library's
options and `load()`'s (`manifest`, `timeout`, `attempts`, `fetch`), passed through as they are. A manifest that can't
be read, or has nothing to show, throws, so a prerendered page fails the build.

`<Screenshot manifest="…" screen="overview" link />`, also a server component, shows one screenshot in the reader's
light or dark mode, with no script or stylesheet ([One screenshot](https://visualci.com/docs/gallery/screenshot/)).

With HTML rendered elsewhere (`render(await load(options))` from `@visualci-com/gallery/render` in `getStaticProps`, a
loader or a build script), use `GalleryMarkup` from `@visualci-com/gallery-react/client`: it hydrates the HTML once it's on
the page and lets the gallery go on unmount.

## Development

`pnpm build && pnpm test` (after `pnpm install` in `clients/gallery`). The tests check the contract's golden fixtures,
React's hydration of them, and build `examples/next` with `next build`.
