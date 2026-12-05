# The gallery contract

One screenshots page from a VisualCI public gallery manifest, rendered by any of the gallery's renderers (the JS
library in `../js`, the Astro component, the Ruby gem, the Python package, the Rust crate) and brought to life by the
JS library's `hydrate()`. Every renderer follows this file, and each one's tests check it against the golden fixtures
in `fixtures/` and `errors/`, so the markup can't drift between languages.

The JS library is the reference implementation: when this file and `../js/src` disagree, fix one of them in the same
change, and regenerate the fixtures (`UPDATE_GOLDEN=1 pnpm test` in `../js`), reviewing their diff.

## Input

1. **The manifest**, `https://app.visualci.com/g/<org>/<project>.json` (https://visualci.com/docs/gallery/):
   `{project, groups: [{name, title?, items: [{name, platform, url, width, height, sha256, since, bytes?, thumb?}]}]}`.
   Only `name`, `title`, `items`, and each item's `name`, `url`, `width`, `height`, `bytes` and `thumb` are read.
   `bytes` is the image's size; `thumb` is a small copy for the cards, `{url, width, height, bytes?}` (VisualCI serves
   a 640 px WebP of each published shot wider than that). Both are optional: a manifest without them shows the
   originals in the cards and the preloader estimates sizes.
2. **Options**, JSON-shaped, every field optional:

   | Option | Default | Meaning |
   | --- | --- | --- |
   | `title` | `"Screenshots"` | The gallery's heading and accessible name. `null`: no heading, the name stays "Screenshots". |
   | `headingLevel` | `2` | The heading's level, clamped to 1–4 (truncated to an integer). |
   | `id` | `"vg"` | The prefix of every id in the markup. |
   | `screens` | `{}` | `{"<screen key>": {title?, caption?}}`. |
   | `order` | `[]` | Screen keys in the order they show. |
   | `groups` | `{}` | `{"<group name>": {title?, size?, fit?}}`: a title over the manifest's; `size` (`"desktop"` or `"phone"`), the size of the group's shots whose names give no width, over the image's shape; `fit`, `"cover"` (the default: the image fills its card, cropped at the bottom) or `"contain"` (shown whole and centred, for a Mac app's windows). |
   | `groupOrder` | `[]` | Group names in the order they show. |
   | `credit` | `true` | The "Screenshots by VisualCI" line; false leaves it out. |
   | `layout` | `"grid"` | `"grid"` or `"strip"`. |
   | `themeSwitch` | `true` | Light and Dark buttons. Always false for the strip. |
   | `seeAll` | `null` | `{href, text?}`: a link under the gallery; `text` defaults to "See all screenshots". |
   | `preload` | `true` | Predictive preloading (Behaviour). `false` turns it off; `{fold?, count?, bytes?, parallel?}` sets its caps, the rest keeping their defaults (250, 500, 50000000, 4). |

   An option set to `null` is the same as leaving it out, except `title`, where `null` means no heading. An empty
   string is kept as it is. Each language takes them in its own spelling (`heading_level`, `group_order`, `theme_switch`, `see_all` in Ruby,
   Python and Rust) with the same meaning.

## Validation

A renderer refuses (fails with an error naming the problem) a manifest or options that break these rules, before
building anything. `errors/*.json` are manifests every renderer must refuse; `option-errors/*.json` are options every
renderer must refuse with the `visualci` fixture's manifest. Each has a `.message` beside it: the error's message,
word for word, in every language. An invalid option's message names it in the contract's spelling
(`gallery option headingLevel is invalid`).

- The manifest is an object with a `groups` array. Each group is an object with a non-empty string `name`, a `title`
  that's absent, null or a string, and an `items` array (possibly empty). Each item is an object with a non-empty
  string `name`, a `url`, and a `width` and `height` that are whole numbers from 1 to 1000000 (JSON numbers with no
  fraction; the limit keeps the density maths below exact in every language's numbers).
- An item's `bytes`, when present and not null, is a whole number from 0 to 10^12; its `thumb`, when present and not
  null, is an object with a `url` as below, a `width` and `height` as above, and a `bytes` that's absent, null or a
  whole number from 0 to 10^12.
- An item's `url` must be an absolute http or https URL: it starts with `http://` or `https://` (scheme in any case)
  and has no character from U+0000 to U+0020 or U+007F anywhere (browsers drop those, so `java\tscript:` would
  still run).
- Options: `title` absent, null or a string; `headingLevel` an integer (then clamped to 1–4); `id` matching
  `^[A-Za-z][A-Za-z0-9_-]*$`; `screens` an object whose values are objects with only `title` and `caption`, each null
  or a string; `groups` the same with only `title` (null or a string), `size` (null, `"desktop"` or `"phone"`) and
  `fit` (null, `"cover"` or `"contain"`); `order` and `groupOrder` arrays of strings; `credit` and
  `themeSwitch` booleans; `layout` `"grid"` or `"strip"`; `seeAll` an object with a string `href` and a `text` that's
  absent, null or a string; `preload` a boolean or an object with only `fold`, `count` and `bytes` (null or a whole
  number from 0 to 10^12) and `parallel` (null or a whole number from 1 to 8). `seeAll.href` is an absolute URL as above, or a relative one: not empty, no character from
  U+0000 to U+0020 or U+007F, and not starting with a scheme (`^[A-Za-z][A-Za-z0-9+.-]*:`).
- The manifest is checked first, then the options in this order, and the first problem is the error: `headingLevel`,
  `title`, `id`, `screens`, `groups`, `order`, `groupOrder`, `credit`, `themeSwitch`, `layout`, `seeAll`, `preload`.
- Other fields, in the manifest or the options, are ignored.

## Reading the manifest

- Renderers that fetch it (at build time, or a server's `fetch` helper) **fail** when it can't be read (a network
  error, a timeout, a status other than 200, JSON that doesn't parse) or has nothing to show. A static site's build
  fails; a request-time helper raises to its caller. There is no "the gallery is updating" page and no empty gallery
  (Nathan, 4 Dec 2026: "if visualci is down it should fail any static site build").
- Retries (the JS library tries 3 times, 20 s each, by default) are the renderer's choice. A manifest that was read
  but has nothing to show fails at once.
- `errors/*.json` are manifests every renderer must refuse, with the message in `errors/*.message`.

## The model

Every renderer builds this, then renders it. `fixtures/<name>/model.json` is the model of
`fixtures/<name>/manifest.json` with `options.json`, as the JS library serializes it (two-space JSON, keys in the
order below, a newline at the end). Renderers in other languages compare it as data, not bytes.

```
{layout, themeSwitch, seeAll: {href, text} | null, title: string | null, label, headingLevel, id, credit,
 preload: null | "off" | {fold, count, bytes, parallel},
 groups: [{name, title, slug, fit, sizes: ["desktop"?, "phone"?], screens: [{key, title, caption | null,
   variants: [{size, theme, url, url2x | null, width, height, bytes | null, bytes2x | null,
     thumb: {url, width, height, bytes | null} | null}]}]}]}
```

### A shot's name

Strip a trailing `.png`, `.jpg`, `.jpeg` or `.webp` (ASCII letters in any case). Split it on `/`: the last part is
`last`, the parts before it joined with `/` are `folder` (possibly empty). Then, in this order, where each pattern
must match the whole of `last` (JS `^…$` without the m flag; Ruby `\A…\z`; Python `re.fullmatch`), `[0-9]` means
ASCII digits only, and `.` means any character at all, line breaks included:

1. `last` matches `([0-9]+)-(light|dark)(-2x)?` and `folder` isn't empty: the screen key is `folder`, the CSS width
   is the number, the theme the word, 2x when the suffix is there. (`screenshots/app/billing/1440-dark-2x`)
2. `last` matches `(.+?)-(light|dark)(?:-([0-9]+))?(-2x)?` (the first group lazy): the key is `folder/` (when there
   is a folder) followed by the first group; the theme, CSS width (when present) and 2x as above.
   (`ios/usage-light`, `overview-dark-1440`, `pages-edit-changed-light-390`)
3. Otherwise the key is the whole name without its extension, with no theme (it stands for both), no CSS width, not
   2x.

Size: with a CSS width (the number's value: leading zeros don't count, so `0390` is 390), under 768 is `phone`, else
`desktop`. Without one, the group's `size` option when set, else an image taller than it is wide (`height > width`)
is `phone`, else `desktop`.

### Pairing

For each manifest group, in order, for each item, in order:

- The item is filed under its screen key and, for its theme (both `light` and `dark` when it has none), the variant
  `<size>-<theme>`.
- A 2x item sets the variant's `url2x` and `bytes2x` (its `bytes`, else null), unless `url2x` is already set.
- Any other item sets the variant's `url`, `width`, `height`, `bytes` (else null) and `thumb` (`{url, width, height,
  bytes}` from the item's, `bytes` null when absent; else null), unless they are already set (the first wins, so the
  same name on a second platform is ignored). When the name gives a CSS width `W` and the image is wider than `W`,
  it was taken at a higher density: `width` is `W` and `height` is
  `floor((2 * height * W + width) / (2 * width))` in integers (half rounds up). Otherwise both are the image's.
- A variant with no `url` (only a 2x copy) is dropped; a screen with no variants is dropped.
- Every size a kept screen has must have both themes, checked once the variants are sorted (below): screens in the
  order their key first appears in the group, each screen's variants desktop before phone, then light before dark, so
  the first broken pair is the same in every language. A screen with a light shot at a size but no dark one (or the
  reverse) is an error naming the screen, its group, the size and the missing theme
  (`gallery screen status in group Web has a light desktop screenshot but no dark one`): one theme's image never
  stands in for the other's. A shot whose name gives no theme counts as both.
- Variants sort `desktop` before `phone`, then `light` before `dark`.

### Screens

- **Title:** `options.screens[key].title`, else made from the key: drop the longest run of leading folder parts that
  every kept screen key in the group shares (screens dropped above don't count) (folder parts are every part but the last), then for each remaining part
  replace each run of `-` and `_` with one space and trim spaces, join the parts with `, `, and upper-case the first
  character (`screenshots/app/billing/free` among `screenshots/app/…` keys: "Billing, free"). Upper-casing uses the
  language's Unicode-aware upper case of that one character.
- **Caption:** `options.screens[key].caption`, else `null`.
- **Order:** keys in `options.order` first, in that order; then the rest, by key, comparing strings by code point.

### Groups

- A group with no screens is dropped. A manifest with no groups left is an error.
- `title`: `options.groups[name].title`, else the manifest group's `title` when it isn't null, else its `name`.
- `fit`: `options.groups[name].fit`, else `"cover"`.
- `slug`: the name lower-cased (ASCII letters only: `A`–`Z` to `a`–`z`), each run of anything other than `a`–`z` and
  `0`–`9` replaced by `-`, leading and trailing `-` removed; `group` when nothing is left. A slug already taken by
  an earlier group (in manifest order) gets `-2`, `-3`, … appended to the base slug until it's free.
- `sizes`: `desktop` and `phone`, in that order, each when any of its screens has a variant at that size.
- **Order:** names in `options.groupOrder` first, in that order (groups with the same name keep their manifest
  order); then the rest, in the manifest's order.

### The rest

`title` is the option (`"Screenshots"` when absent), `label` is the title or "Screenshots" when it's null,
`layout`, `themeSwitch` (`layout == "grid"` and the option isn't false), `seeAll` (`null`, or `{href, text}` with
the default text), `headingLevel`, `id`, `credit` as above. `preload`: `null` when the option is absent, null or
true; `"off"` when false; else the caps with every key filled in from the defaults.

## The markup

`fixtures/<name>/gallery.html` is the exact output: every renderer produces it byte for byte. The JS library's
`src/render.ts` is the reference; this is what it does.

- Text and attribute values are escaped by replacing `&` `<` `>` `"` `'` with `&amp;` `&lt;` `&gt;` `&quot;` `&#39;`
  (in that order, `&` first), and nothing else. Attribute values are always in double quotes. Numbers are plain
  integers.
- The output is lines joined with `\n`, ending with `\n`. No indentation. Each line below is one line of output; a
  line in brackets is present only when its condition holds.
- `h(n)` is the heading element `h<min(headingLevel + n, 6)>`. `B` is 0 when `title` is null, else 1.
- The section's starting size `S`: for the grid, the first group's first size; for the strip, `desktop` when any
  group has a desktop variant, else `phone`.

```
<section class="vg" data-vg data-vg-layout="{layout}" aria-label="{label}" data-vg-size="{S}"[ data-vg-theme-source="page" when !themeSwitch][ data-vg-preload="off" when preload is "off"][ data-vg-preload="fold={fold} count={count} bytes={bytes} parallel={parallel}" when preload has caps]>
[<h(0) class="vg-title">{title}</h(0)>                                 when title isn't null]
… the grid's or the strip's lines …
[<p class="vg-see-all"><a href="{seeAll.href}">{seeAll.text}</a></p>    when seeAll]
[<p class="vg-credit">Screenshots by <a href="https://visualci.com">VisualCI</a></p>   when credit]
<dialog class="vg-box" aria-labelledby="{id}-box-title">
<div class="vg-box-bar"><h(B) class="vg-box-title" id="{id}-box-title"></h(B)><div class="vg-controls">{THEMES if themeSwitch}{SIZES(desktop phone, " vg-box-sizes") if grid}{STEP(-1)}{STEP(1)}</div>{CLOSE}</div>
<div class="vg-box-view"></div>
</dialog>
</section>
```

with these fragments (no newlines inside them):

- `THEMES`: `<div class="vg-seg" role="group" aria-label="Theme"><button type="button" data-vg-set-theme="light" aria-pressed="false">Light</button><button type="button" data-vg-set-theme="dark" aria-pressed="false">Dark</button></div>`
- `SIZES(sizes, extra)`: `<div class="vg-seg{extra}" role="group" aria-label="Screen size">` then for each size
  `<button type="button" data-vg-set-size="{size}" aria-pressed="false">{Desktop|Phone}</button>`, then `</div>`.
- `STEP(-1)`: `<button type="button" class="vg-icon" data-vg-step="-1" aria-label="Previous screen">‹</button>`;
  `STEP(1)`: the same with `1`, `Next screen` and `›`; `CLOSE`:
  `<button type="button" class="vg-icon" data-vg-close aria-label="Close">×</button>`.

### The grid

With more than one group, the tabs:

```
<div class="vg-tabs" role="tablist" aria-label="{label}">
<button type="button" role="tab" id="{id}-tab-{slug}" aria-controls="{id}-panel-{slug}" aria-selected="{true for the first, else false}" tabindex="{0 for the first, else -1}">{name}</button>   (one line per group)
</div>
```

Then for each group, `i` its index:

```
<div class="vg-panel" id="{id}-panel-{slug}" data-vg-sizes="{sizes joined with a space}"[ role="tabpanel" aria-labelledby="{id}-tab-{slug}" with tabs][ hidden when i > 0]>
<div class="vg-bar"><h(B) class="vg-group-title">{group title}</h(B)>[<div class="vg-controls">{THEMES if themeSwitch}{SIZES(sizes, "") if two sizes}</div> when either]</div>
<ul class="vg-grid">
{CARD(screen, group sizes, h(B + 1), with caption)}   (one line per screen)
</ul>
</div>
```

### The strip

Every screen of every group, in order, that has a variant at size `S`, in one row:

```
<div class="vg-panel" id="{id}-strip" data-vg-sizes="{S}">
<div class="vg-strip"><button type="button" class="vg-icon vg-strip-prev" data-vg-scroll="-1" aria-label="Scroll back">‹</button>
<ul class="vg-grid vg-track">
{CARD(screen, [S], h(B), without caption)}   (one line per screen)
</ul>
<button type="button" class="vg-icon vg-strip-next" data-vg-scroll="1" aria-label="Scroll forward">›</button></div>
</div>
```

### A card

`CARD(screen, sizes, heading, caption?)`: for each size in `sizes` at which the screen has variants (`shown`, in
order), the images: one image for both themes (`light dark`) when the size's two variants have the same `url`,
`url2x` and thumb `url`; else one image per variant, for its theme. `first` is the first variant of the first shown size.

```
<li class="vg-card" data-vg-screen="{key}" data-vg-sizes="{shown joined with a space}"[ data-vg-fit="contain" when the group's fit is contain]><a class="vg-thumb" href="{first.url}" data-vg-open aria-label="{title}: view full size">{IMAGES}</a><heading class="vg-card-title">{title}</heading>[<p class="vg-caption">{caption}</p> when wanted and not null]</li>
```

An image, for a variant and the themes it's shown in (`light`, `dark`, or `light dark`):

```
<img class="vg-img" data-vg-size="{size}" data-vg-theme="{themes, joined with a space}" src="{thumb.url, else url}"[ data-src-full="{url}" when thumb][ data-src-2x="{url2x}"][ data-vg-bytes="{thumb.bytes when thumb, else bytes}" when not null][ data-vg-full-bytes="{bytes}" when thumb and bytes isn't null][ data-vg-2x-bytes="{bytes2x}" when url2x and bytes2x isn't null] width="{width}" height="{height}" alt="{title}, {desktop|phone}, {themes, joined with " and "}" loading="lazy" decoding="async">
```

`width` and `height` stay the original's: a thumbnail has the same shape, and the full-size view and its fit rule use
them. The card's link (`first.url`) is the original.

## Behaviour

`hydrate(el)` (the JS library) works from the markup alone:

- The gallery's theme and size are attributes on the section (`data-vg-theme`, `data-vg-size`), and the CSS shows
  only the matching image in each card, and only the cards with a variant at that size. Every attribute is
  `data-vg-*`, so a site's own `[data-theme]` rules don't reach the gallery. Before the script runs, the theme
  follows `<html data-theme>` when it's set, else the reader's setting, and the size is `S`.
- Theme: `<html data-theme="light|dark">` when set, else `prefers-color-scheme`. With the Light and Dark buttons the
  reader then chooses; without them (`data-vg-theme-source="page"`) the gallery follows `<html data-theme>` as it
  changes.
- Size: phone on a screen narrower than 48rem, else desktop. A tab without the chosen size shows the size it has,
  without changing the choice.
- Tabs follow the WAI-ARIA tabs pattern: one panel at a time, arrow keys, Home and End, roving tabindex.
- A card is a link to the image it shows, so it works without the script, with a modified or middle click, and in a
  browser without `<dialog>`. Otherwise a click opens the full-size view: a modal `<dialog>` with the same switches
  (only the sizes the open screen has), previous and next (buttons and arrow keys) through the cards shown at that size, Escape or a click on the backdrop
  to close, and focus back on the card. The view shows the original (`data-src-full`, else `src`), with a
`data-src-2x` copy as its 2x source. One screen's worth fits the view whole with no
  scroll: a card with `data-vg-fit="contain"`, a phone image at most 2.4 times as tall as it is wide, or a desktop
  image at most 0.8 times as tall as it is wide (the view and the dialog get `data-vg-fit`). A taller full-page capture scrolls
  inside the view. While the view is open the page behind it doesn't scroll.
- The strip's buttons scroll it by most of its width (instantly with reduced motion) and are disabled at its ends,
  checked again when its width changes.
- An image that can't load is replaced by its alt text, in the same place.

### Preloading

Unless the section has `data-vg-preload="off"` (or `hydrate(el, {preload: false})`), the gallery preloads the images a
reader is likely to look at next. It starts after the page's load event, in idle time (`requestIdleCallback`), with at
most `parallel` requests at once at low fetch priority, so it never competes with the page.

- **The order**, thumbnails (the cards' `src`) before full-size images at every stage: the shown tab's cards above the
  fold (in the viewport), in the shown theme; the rest of the shown tab; the cards above the fold of every other tab,
  from the next one on (hidden tabs can't be measured: their fold is estimated from the shown tab's, a phone card
  being half as wide as a desktop one); the rest of each other tab, one at a time; the same again in the other theme;
  then the full-size images (`data-src-full`, or `data-src-2x` on a high-density screen) in the same order. An image
  shown in both themes is fetched once.
- **The caps**: up to `fold` of the shown tab's above-the-fold thumbnails always load. Past them, the queue stops at
  `count` images or `bytes` bytes (`data-vg-*bytes` where the manifest gives them, else an estimate of 0.1 bytes a
  pixel). What the reader does is never capped.
- **What the reader does jumps the queue**: opening a tab loads its cards (above the fold first) at high priority;
  hovering or focusing a tab starts its above-the-fold cards; the full-size view loads the next screen, the one after,
  the previous one and the one before that. A request no longer wanted is dropped, not left running.
- **A slow or metered connection**: with Save-Data, a 2G `effectiveType` or `prefers-reduced-data`, only the shown
  tab's thumbnails. Most browsers report none of these, so the preloader also measures its own requests (bytes over
  time across the latest six, from Resource Timing where the server allows, else the request's own clock and the
  estimate): under 125 KB/s it drops to the shown tab's thumbnails, two at a time, and back when the rate recovers.
