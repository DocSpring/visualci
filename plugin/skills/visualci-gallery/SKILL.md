---
name: visualci-gallery
description: "Publishes a project's approved screenshots from VisualCI as a public gallery and puts a screenshots page on the project's own site (light and dark, desktop and phone, tabs, a full-size view) with the gallery library for its stack, JS, Astro, Ruby/Rails, Python/Django/Flask or Rust/Askama/Loco, themed to the site. Use when the user wants screenshots of their app on their website, docs or README that update when a change is approved, or asks for a screenshots page or gallery. Not for reviewing changes."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/gallery.md
---

<!-- Generated from frontend/content/docs/gallery.md by frontend/scripts/skills.mjs. Edit the page. -->

# Public gallery

VisualCI can serve the screenshots your tests take on your own pages: the docs, a README, a product page. Each published screenshot has one stable URL that always serves its approved version on the default branch, so the pictures on your site change when an agent approves a change, with no images in git.

Two examples: VisualCI's own [screenshots page](https://visualci.com/screenshots/) and the images on its homepage, and [Fleetlayer's screenshots](https://fleetlayer.ai/screenshots/).

## Show it on your site

A gallery library turns the manifest into a screenshots page: a tab for each group, a card for each screen, light/dark and desktop/phone switches, and a full-size view with previous and next. Pick the one for your site's stack:

- [JavaScript](https://visualci.com/docs/gallery/js.md): any page, with a script tag or a bundler, or rendered at build time.
- [Astro](https://visualci.com/docs/gallery/astro.md): a component that renders at build time.
- [React and Next.js](https://visualci.com/docs/gallery/react.md): a server component for Next.js's app router, or HTML you render yourself.
- [Docusaurus](https://visualci.com/docs/gallery/docusaurus.md): a plugin and an MDX component.
- [VitePress](https://visualci.com/docs/gallery/vitepress.md): a Vite plugin and a Vue component.
- [MkDocs](https://visualci.com/docs/gallery/mkdocs.md): a fenced block in any page, with Material for MkDocs.
- [Hugo](https://visualci.com/docs/gallery/hugo.md): a shortcode in any page, or a partial in a layout.
- [Ruby](https://visualci.com/docs/gallery/ruby.md): Rails, or any Rack app.
- [Python](https://visualci.com/docs/gallery/python.md): Django, Flask, or Jinja.
- [Rust](https://visualci.com/docs/gallery/rust.md): Askama, Loco and axum, or plain.

They all render the same HTML, take the same [options](https://visualci.com/docs/gallery/options.md), and take your site's look through CSS variables. A page built at deploy time fails its build when the manifest can't be read, so it never ships without its screenshots.

For one screenshot in a page or a README, in the reader's light or dark mode, see [One screenshot](https://visualci.com/docs/gallery/screenshot.md).

To set one up from a prompt, an agent with VisualCI's MCP server loads the `visualci-gallery` skill with `get_skill`, or reads this page's Markdown copy.

The steps, for any stack:

1. Name your screenshots so the gallery can pair them: `<screen>/<width>-<theme>` (`screenshots/app/billing/1440-light`) or `<screen>-<theme>[-<width>]` (`overview-dark-390`). See [Naming screenshots](https://visualci.com/docs/gallery/options.md#naming-screenshots).
2. Publish them: a `gallery:` section in `visualci.yml` (below), merged, and the gallery switched on in the project's settings.
3. Check the manifest, `https://app.visualci.com/g/<org>/<project>/gallery.json`, lists them. It answers 404 until a build on the default branch has published something.
4. Add the page with your stack's library, pinned to a version, and set its `--vg-*` variables to your site's colours.

### Build the site after the screenshots

A page rendered at build time shows the manifest as it was when the site built. If the site builds in the same CI run that takes the screenshots, it reads the previous build's gallery: a new screen, title or description shows only after the next deploy. Build or deploy it after the screenshots step has finished, with the step waiting for VisualCI to process the build. In GitHub Actions:

```yaml
jobs:
  screenshots:
    runs-on: ubuntu-24.04 # fixed release: a new ubuntu-latest changes fonts, and every screenshot with it
    steps:
      # … take the screenshots
      - uses: DocSpring/visualci-action@v1 # with the workflow's id-token: write permission
        with:
          upload: screenshots --platform chromium-linux
          wait: true
  site:
    needs: screenshots
    # … build and deploy the site
```

Elsewhere, `visualci upload` then `visualci build finalize --wait` waits the same way. Under the project's default `review` mode it returns once the build is processed, without waiting for a review. A change that waits for a review is published when it's approved, and its pictures change at their URLs at once. To pick up a new screen or title approved later, build the site again, on a schedule or by hand. A page that loads the manifest in the browser ([JavaScript](https://visualci.com/docs/gallery/js.md) with a script tag) is always current.

## Choose what's public

First turn the gallery on: a new project's gallery is off, so nothing it names is public until someone with admin rights switches it on in the project's **Settings** tab, or with `update_project` and `gallery_enabled: true` over MCP. While it's off, each build whose `visualci.yml` names a gallery says so in its warnings.

Then name groups of screenshots in `visualci.yml`. Nothing is public unless a group includes it:

```yaml
gallery:
  groups:
    - name: iOS
      include: ["ios/**"]
    - name: Web
      title: In the browser
      include: ["screenshots/**/1440-*", "screenshots/**/390-*"]
```

Each group has a `name`, an optional `title`, and `include`: snapshot globs, where `*` stays within one segment of the name and `**` crosses them. A screenshot belongs to the first group that includes it. Screenshots (images) are published, and PDFs only from a group that asks for them (see [PDFs](#pdfs)). Both come from one environment: `ci`, what CI runs send, unless `environment` names another. A laptop's `visualci check` runs are never published. To feed the gallery from your own machine instead of CI, see [Publish from your laptop](https://visualci.com/docs/gallery/without-ci.md).

The newest CI build on the default branch decides the groups, so a change to them goes live when it merges.

### Titles and descriptions

Give each screen a title and a description in `entries`, by a screenshot's name or a glob. The manifest carries them on each image, and the gallery libraries use them for the card's heading, its caption and the images' alt text:

```yaml
gallery:
  groups:
    - name: Web
      include: ["screenshots/**"]
  entries:
    "screenshots/app/billing/**":
      title: Billing
      description: Plans, credits and invoices.
    "screenshots/app/newSession/**":
      title: New session
  strict: true
```

A screenshot's exact name wins, then the longest glob that matches it. Without a title, the gallery makes one from the name (`newSession` becomes "New session", `APIKeys` "API keys"), and each build's warnings list the screenshots that have none. `strict: true` fails the build instead, so a new screen can't be published without a title. A title is at most 200 characters, a description 1,000.

To find out before CI runs, give `visualci config check --names` the names the gallery's environment will send (one a line, `-` for stdin). It fails the same way, and names the globs to add.

### PDFs

A group publishes the PDFs its globs match when it has `pdfs: true`. It's off by default, so a glob written for screenshots never makes your PDFs public:

```yaml
gallery:
  groups:
    - name: Samples
      include: ["samples/*.pdf"]
      pdfs: true
```

Each PDF is published twice over: the file itself, for a "download the sample" link, and an image of each page, for showing it on a page. The page images are the ones VisualCI compares, at your project's DPI, so publishing draws nothing new. Titles and descriptions from `entries` go on PDFs too, but an untitled PDF doesn't warn or fail the build. `pdfs` needs VisualCI's CLI 0.2.88 or later.

## What's served

Always the approved version on the default branch: what the next build there would compare with. A pull request's change, a pending change or a rejected one never reaches the public URL. Approving the change is what publishes it.

- **One image per screenshot:** `https://app.visualci.com/g/<org>/<project>/<name>.png`, for example `/g/acme/web/screenshots/home/1440-light.png`. It serves the image exactly as your test saved it, in its own format (`.png`, `.jpg` or `.webp`). A name that exists on more than one platform gets `@<platform>` before the extension.
- **A thumbnail of each screenshot:** `https://app.visualci.com/g/<org>/<project>/<name>.thumb.webp`, a WebP for cards and previews: 640 px wide with the screenshot's aspect ratio, or at the screenshot's own size when it's 640 px wide or narrower (a phone's full-page shot, about a third of the PNG's bytes). A screenshot wider than 640 px and more than four times as wide as it's tall, or as tall as it's wide, is cropped from its top-left corner to 4:1 first, so the thumbnail shows its start. One cropped sideways (a long score) is 400 px tall, or the crop's height when that's less, rather than 640 px wide, so a card it fills stays sharp. The manifest gives each thumbnail's own size. A narrow screenshot that isn't a PNG, is under 16 KB, or that a WebP saves little on, has none (the original is small enough), and neither do `-2x` copies (use the 1x screenshot's). It follows approvals like the screenshot's own URL, a few seconds behind, and goes when the screenshot leaves the gallery.
- **A PDF and its pages:** `https://app.visualci.com/g/<org>/<project>/<name>.pdf` serves the approved PDF as a download (`Content-Disposition: attachment`), never opened on VisualCI's own site, where a PDF's scripts would run. Each page is `/g/<org>/<project>/<name>/page-<n>.png`, counted from 1. A name ending in `.pdf` keeps it once: `samples/invoice.pdf` has its pages at `samples/invoice/page-1.png`. A page past the last is a 404.
- **The manifest:** `https://app.visualci.com/g/<org>/<project>/gallery.json` lists the groups in order, and each screenshot's name, platform, URL, size in pixels and bytes, hash, and thumbnail when it has one. Its earlier URL, `/g/<org>/<project>.json`, still works, but ad blockers block it when the project is named like an analytics script (`umami`, `plausible` or `matomo`), so use `gallery.json`:
- **Caching:** use each image's URL as the manifest gives it. It ends in `?v=` and the start of the image's hash, so a new picture gets a new URL and browsers and CDNs keep each one for good: an approved change shows as soon as your page has the new manifest. An old `?v=` redirects to the current picture. Without `?v=`, the URL always serves the latest picture, and caches keep it, and the manifest, for a minute.

```json
{
  "project": "acme/web",
  "groups": [
    {
      "name": "Web",
      "title": "In the browser",
      "items": [
        {
          "name": "screenshots/home/1440-light",
          "platform": "",
          "url": "https://app.visualci.com/g/acme/web/screenshots/home/1440-light.png?v=9f2c41d07a5e",
          "width": 1440,
          "height": 900,
          "bytes": 182344,
          "sha256": "9f2c41d07a5e…",
          "since": "2026-12-01T09:12:44+00:00",
          "color": "#1e1f22",
          "thumbhash": "YJqGPQw7sFlslqhFafSE+Q6oJ1h2iHB2Rw==",
          "snapshot": "https://app.visualci.com/acme/web/builds/42/snapshots/0193…",
          "thumb": {
            "url": "https://app.visualci.com/g/acme/web/screenshots/home/1440-light.thumb.webp?v=4b81c6e2d930",
            "width": 640,
            "height": 400,
            "bytes": 23110
          }
        }
      ]
    }
  ],
  "builds": [
    {
      "suite": "default",
      "number": 42,
      "commit": "3e1d0c5b…",
      "review": "approved",
      "url": "https://app.visualci.com/acme/web/builds/42"
    }
  ]
}
```

`since` is when that picture first appeared: a build that keeps it as it was doesn't move it.

A group that publishes PDFs lists them under `documents`, apart from `items`, so gallery libraries that draw every item as an image aren't shown a PDF. Each has the PDF's URL, size and hash, the DPI its pages were drawn at, and its pages. A page shows at its printed size when it's `width × 96 / dpi` CSS pixels wide:

```json
"documents": [
  {
    "name": "samples/invoice.pdf",
    "platform": "",
    "url": "https://app.visualci.com/g/acme/web/samples/invoice.pdf?v=51d0a7c3e2f9",
    "bytes": 48211,
    "sha256": "51d0a7c3e2f9…",
    "since": "2026-12-01T09:12:44+00:00",
    "dpi": 140,
    "pages": [
      {
        "url": "https://app.visualci.com/g/acme/web/samples/invoice/page-1.png?v=c08e4a91b7d2",
        "width": 1190,
        "height": 1540,
        "bytes": 96410,
        "sha256": "c08e4a91b7d2…"
      }
    ]
  }
]
```

A released [version](https://visualci.com/docs/gallery/versions.md) keeps its images only: its manifest has no `documents`, and the PDFs' URLs always serve the latest approved PDF.

`color` (its average colour, `#rrggbb`) and `thumbhash` (a [ThumbHash](https://evanw.github.io/thumbhash/) of it, base64) are what a card shows until the picture loads: the gallery libraries draw the blur over the colour, so a dark screenshot never flashes white. A picture published before VisualCI worked them out gets them within a day or so, in the gallery's manifest and in each version's.

When the project's builds are public, `snapshot` is the page in VisualCI where the picture came from (the change that made it, beside the picture before); `builds` lists the builds the gallery is drawn from, the newest on the default branch for each suite. A script that builds a page from the manifest can compare `commit` with its own to wait until the gallery has caught up. A private project's manifest leaves out both, and says nothing else about its builds either.

Once the project [reports versions](https://visualci.com/docs/gallery/versions.md), the manifest also lists them, each with a manifest of its own that keeps the gallery as it was at that release.

Its pictures change only when an image does, so a site can build its own gallery from it. Light and dark, or phone and desktop, are separate screenshots with their own URLs; pairing them is up to your page.

Every gallery URL works from any site (`Access-Control-Allow-Origin: *`), including one that turns on cross-origin isolation (`Cross-Origin-Resource-Policy: cross-origin`). A URL with a query string (`?v=2`, a tracking parameter) redirects to the same URL without it; any other URL is a 404.

## Caching and cost

Cloudflare keeps each image, thumbnail, PDF, page image and the manifest for a day, and VisualCI clears its copy of exactly the URLs an approval changes, so a new version shows up within seconds. Browsers check again after five minutes.

An image, thumbnail, PDF or page image VisualCI's own servers send (the first request after an approval, or after Cloudflare's day runs out) costs its organization one credit. Requests Cloudflare answers, 304s, 404s and the manifest are free. A gallery keeps working when the organization is out of credits; see [Credits and plans](https://visualci.com/docs/reference/credits.md).

## See and turn off

The project's **Settings** tab lists everything that's public, with a switch that takes the whole gallery down. `get_project` over MCP returns the same list as `gallery`, and `update_project` with `gallery_enabled: false` turns it off.

This skill is the page https://visualci.com/docs/gallery.md. All of VisualCI's documentation: https://visualci.com/llms.txt
