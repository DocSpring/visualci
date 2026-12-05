---
title: Gallery in JavaScript
description: Show a VisualCI screenshots gallery on any page with the visualci-gallery library, from a script tag, a bundler, or HTML rendered when the site builds.
---

The `visualci-gallery` library turns a [public gallery](/docs/gallery/)'s manifest into a screenshots page: a tab for each group, light and dark, desktop and phone, and a full-size view. It has no dependencies and works with any framework, or none. On an Astro site, use [the Astro component](/docs/gallery/astro/) instead.

There are three ways to use it:

- A script tag and `mount()`, with no build step. The browser reads the manifest when the page opens.
- A bundler: install it from npm, import it and call `mount()`.
- Rendered when the site builds, with `visualci-gallery/render`, then `hydrate()` in the browser. The screenshots are in the page's HTML, and the build fails when the manifest can't be read.

Each needs your project's manifest URL, `https://app.visualci.com/g/<org>/<project>.json`, which works once the project's gallery is on. The examples use `acme/web`. Every snippet below is a file, or part of one, from the [examples](https://github.com/DocSpring/visualci/tree/main/clients/gallery/js/examples), which run in VisualCI's tests.

## A script tag

Load the stylesheet and the script from jsDelivr, with the version in the URL, and call `VisualCIGallery.mount()` on an empty element:

<!-- example: clients/gallery/js/examples/cdn/index.html -->
```html
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Screenshots</title>
  <link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/visualci-gallery@0.1.0/dist/gallery.css">
</head>
<body>
  <div id="screenshots"></div>
  <script src="https://cdn.jsdelivr.net/npm/visualci-gallery@0.1.0/dist/gallery.iife.js"></script>
  <script>
    VisualCIGallery.mount(document.getElementById("screenshots"), {
      manifest: "https://app.visualci.com/g/acme/web.json",
      screens: {
        overview: { title: "Overview", caption: "Everything at a glance." }
      },
      order: ["overview"]
    });
  </script>
</body>
</html>
```

`gallery.iife.js` is one ES5 file that sets `window.VisualCIGallery`, with the same functions as the npm package: `mount`, `hydrate`, `load` and `render`. To serve the files yourself, copy `dist/gallery.css` and `dist/gallery.iife.js` from the npm package into your site.

## With a bundler

Install the package:

```sh
npm install visualci-gallery@0.1.0
```

Give the page an empty element:

<!-- example: clients/gallery/js/examples/bundler/index.html -->
```html
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Screenshots</title>
  <script type="module" src="./main.ts"></script>
</head>
<body>
  <div id="screenshots"></div>
</body>
</html>
```

Then import the library and its stylesheet, and mount the gallery:

<!-- example: clients/gallery/js/examples/bundler/main.ts -->
```ts
import { mount } from "visualci-gallery";
import "visualci-gallery/gallery.css";

mount(document.getElementById("screenshots")!, {
  manifest: "https://app.visualci.com/g/acme/web.json",
  screens: {
    overview: { title: "Overview", caption: "Everything at a glance." },
  },
  order: ["overview"],
});
```

`mount()` reads the manifest, renders the gallery into the element and hydrates it. It returns a promise of the gallery, which has `setTheme()`, `setSize()`, `open()`, `close()` and `destroy()`. Mounting again on the same element replaces the gallery.

## Rendered when the site builds

`visualci-gallery/render` has the half of the library that needs no browser: `load()` reads the manifest and `render()` returns the gallery's HTML. Run it when your site builds, and the screenshots are in the page before any script runs. This build step puts the gallery where the page has a `<!-- gallery -->` comment:

<!-- example: clients/gallery/js/examples/prerender/build.mjs -->
```js
// Run when the site builds: node build.mjs
// load() throws when the manifest can't be read, so the build fails rather than shipping an empty page.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { load, render } from "visualci-gallery/render";

const model = await load({
  manifest: "https://app.visualci.com/g/acme/web.json",
  screens: {
    overview: { title: "Overview", caption: "Everything at a glance." },
  },
  order: ["overview"],
});

const page = readFileSync("src/screenshots.html", "utf8").replace("<!-- gallery -->", render(model));
mkdirSync("dist", { recursive: true });
writeFileSync("dist/screenshots.html", page);
```

The page, `src/screenshots.html`, loads what your bundler makes from `client.ts`:

<!-- example: clients/gallery/js/examples/prerender/src/screenshots.html -->
```html
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Screenshots</title>
  <link rel="stylesheet" href="/assets/client.css">
  <script type="module" src="/assets/client.js"></script>
</head>
<body>
  <main id="screenshots"><!-- gallery --></main>
</body>
</html>
```

<!-- example: clients/gallery/js/examples/prerender/client.ts -->
```ts
import { hydrate } from "visualci-gallery";
import "visualci-gallery/gallery.css";

hydrate(document.getElementById("screenshots")!);
```

`hydrate()` adds the tabs, the switches and the full-size view to HTML that's already there. Without a bundler, load the two files from jsDelivr as in [A script tag](#a-script-tag) and call `VisualCIGallery.hydrate(document.getElementById("screenshots"))`. It works from the markup alone, so it also brings HTML from the Ruby, Python and Rust libraries to life.

The image URLs always serve the approved version, so a changed screenshot shows on your site without a rebuild. A new screenshot, or one whose size changed, shows after the next build.

## Options

`mount()` and `load()` take the gallery's options next to `manifest`. This one gives the gallery a heading, gives two screens a title and a caption, puts two screens first, renames a group and shows its windows whole, and puts the iPhone tab first:

<!-- example: clients/gallery/js/examples/bundler/options.ts -->
```ts
import { mount } from "visualci-gallery";
import "visualci-gallery/gallery.css";

mount(document.getElementById("screenshots")!, {
  manifest: "https://app.visualci.com/g/acme/web.json",
  title: "See it in action",
  headingLevel: 2,
  screens: {
    overview: { title: "Overview", caption: "What needs you, at a glance." },
    "ios/sessions": { title: "Sessions", caption: "Every session on every machine." },
  },
  order: ["overview", "access"],
  groups: {
    "Mac approver": { title: "On the Mac", fit: "contain" },
  },
  groupOrder: ["iPhone", "Web"],
});
```

A screen's key is its screenshots' name without the theme and width: `overview-light-1440` and `overview-dark-390` are the screen `overview`. Groups go by the names in `visualci.yml`'s `gallery` section. `title: null` leaves the heading out, for a page that has its own. Give each gallery on a page its own `id`.

`mount()` and `load()` also take `timeout` (milliseconds for each try, default 20000), `attempts` (default 3) and `fetch` (one to use in place of the global `fetch`). [Gallery options](/docs/gallery/options/) describes every option, and how screenshot names pair into screens.

## Theming

`gallery.css` follows the page's text colour and `color-scheme` out of the box. To give the gallery your site's look, set the `--vg-*` variables to your own tokens. When the tokens change with your site's theme, the gallery's colours change with them:

<!-- example: clients/gallery/js/examples/theme/site.css -->
```css
/* The site's own tokens, light and dark. */
:root {
  --color-text: #1c2024;
  --color-text-muted: #60646c;
  --color-bg: #ffffff;
  --color-surface: #f4f5f7;
  --color-border: #dfe1e6;
  --color-brand: #3e63dd;
  --radius: 10px;
}
[data-theme="dark"] {
  --color-text: #edeef0;
  --color-text-muted: #9ba1a6;
  --color-bg: #111113;
  --color-surface: #1b1b1f;
  --color-border: #2e3035;
  --color-brand: #8da4ef;
}

/* The gallery in the site's colours. ":root .vg" outranks the gallery's own ".vg", whichever stylesheet loads first. */
:root .vg {
  --vg-ink: var(--color-text);
  --vg-ink-2: var(--color-text);
  --vg-muted: var(--color-text-muted);
  --vg-paper: var(--color-bg);
  --vg-paper-2: var(--color-surface);
  --vg-rule: var(--color-border);
  --vg-accent: var(--color-brand);
  --vg-radius-md: var(--radius);
  --vg-radius-lg: calc(var(--radius) * 1.5);
  --vg-title-size: 2.25rem;
}
```

`gallery.css` sets its defaults on `.vg`, so a rule on `.vg` alone wins only if your stylesheet loads after it. `:root .vg` wins either way. Set the variables on `.vg` itself: on an element around the gallery they're overridden by those defaults. [Gallery options](/docs/gallery/options/#theming) lists every variable.

## Light and dark

By default each group has Light and Dark buttons. The gallery starts in the page's theme (`<html data-theme="light">` or `"dark"` when it's set, otherwise the reader's system setting), and the buttons switch the screenshots. They don't change your page.

If your site has its own theme toggle on `<html data-theme>`, turn the buttons off with `themeSwitch: false`. The gallery then follows `data-theme` as it changes, and the reader's system setting when it isn't set:

<!-- example: clients/gallery/js/examples/bundler/follow-page.ts -->
```ts
import { mount } from "visualci-gallery";
import "visualci-gallery/gallery.css";

mount(document.getElementById("screenshots")!, {
  manifest: "https://app.visualci.com/g/acme/web.json",
  themeSwitch: false,
});

// The site's own toggle sets <html data-theme>, and the gallery follows it.
document.getElementById("theme-toggle")!.addEventListener("click", () => {
  const html = document.documentElement;
  html.dataset.theme = html.dataset.theme === "dark" ? "light" : "dark";
});
```

A site that marks its theme some other way (a `dark` class) can call `setTheme("dark")` on the gallery that `mount()` returns.

## When the manifest can't be read

`load()` tries three times, 20 seconds each, then throws an error that names the URL. It also throws when the manifest has nothing to show or an option is invalid. Rendered when the site builds, that error stops the build: `build.mjs` above exits 1 and writes nothing, and the site you have keeps serving its last copy.

`mount()` runs in the reader's browser, so nothing can stop a build. When the manifest can't be read, the element says "The screenshots couldn't be loaded." and the promise rejects with the same error. Add a `.catch()` if you want to report it.

## Pinning the version

Install an exact version, so an update to the library is a change you make:

```sh
npm install --save-exact visualci-gallery@0.1.0
```

From jsDelivr, keep the full version in both URLs, as above: `https://cdn.jsdelivr.net/npm/visualci-gallery@0.1.0/dist/gallery.css` and `https://cdn.jsdelivr.net/npm/visualci-gallery@0.1.0/dist/gallery.iife.js`. A URL without a version, or with `@latest` or `@0`, changes under you. The stylesheet and the script go together, so update both URLs at once.

## A band on the homepage

The strip layout shows every screen at one size in a single row that scrolls sideways, with no tabs and no captions. With `seeAll` it links to the full page:

<!-- example: clients/gallery/js/examples/bundler/strip.ts -->
```ts
import { mount } from "visualci-gallery";
import "visualci-gallery/gallery.css";

mount(document.getElementById("home-screenshots")!, {
  manifest: "https://app.visualci.com/g/acme/web.json",
  layout: "strip",
  title: null,
  credit: false,
  order: ["overview", "access"],
  seeAll: { href: "/screenshots/" },
});
```

A strip has no Light and Dark buttons: it follows the page, as with `themeSwitch: false`. `seeAll`'s text is "See all screenshots" unless you give it a `text`.
