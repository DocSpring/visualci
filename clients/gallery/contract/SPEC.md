# The gallery contract

One screenshots page from a VisualCI public gallery manifest, rendered by any of the gallery's renderers (the JS
library in `../js`, the Astro component, the Ruby gem, the Python package, the Rust crate) and brought to life by the
JS library's `hydrate()`. Every renderer follows this file, and each one's tests check it against the golden fixtures
in `fixtures/` and `errors/`, so the markup can't drift between languages.

The JS library is the reference implementation: when this file and `../js/src` disagree, fix one of them in the same
change, and regenerate the fixtures (`UPDATE_GOLDEN=1 pnpm test` in `../js`), reviewing their diff.

## Input

1. **The manifest**, `https://app.visualci.com/g/<org>/<project>/gallery.json` (https://visualci.com/docs/gallery/):
   `{project, groups: [{name, title?, items: [{name, platform, url, width, height, sha256, since, snapshot?, bytes?,
   thumb?, color?, thumbhash?, title?, description?}]}]}`. Only `name`, `title`, `items`, and each item's `name`, `url`,
   `width`, `height`, `bytes`, `thumb`, `since`, `snapshot`, `color`, `thumbhash`, `title` and `description` are read.
   An item's `title` and `description` come from visualci.yml's `gallery.entries`: the screen's title (so its alt text)
   and caption (Screens). One that isn't a non-empty string is ignored, never an error. `since` is when that picture first appeared, an RFC 3339 time in UTC (it changes
   only when the image does); one that isn't a string is ignored, never an error. `snapshot` is the page in VisualCI
   that shows where the picture came from, in a public project's manifest only; one that isn't an absolute http or
   https URL (as an item's `url`, below) is ignored, never an error.
   `color` is the image's average colour, `#rrggbb` (composited over white where it's transparent), and `thumbhash`
   a [ThumbHash](https://evanw.github.io/thumbhash/) of it in standard base64 with padding: what a card and the
   full-size view show until the image loads (Behaviour). A `color` that isn't a string of `#` and six hex digits
   (either case; the model has it lower-cased), or a `thumbhash` that isn't a string of 8 to 100 characters of
   standard padded base64, is ignored, never an error. Both are optional: items published before the server computed
   them have neither.
   `bytes` is the image's size; `thumb` is a small copy for the cards, `{url, width, height, bytes?}` (VisualCI serves
   a 640 px WebP of each published shot wider than that, and one at its own size of a narrower shot when that's worth it). Both are optional: a manifest without them shows the
   originals in the cards and the preloader estimates sizes.
   A project that reports releases (https://visualci.com/docs/gallery/versions/) lists them in `versions`, newest
   first: `[{key, label, released_at, manifest}]`, `manifest` being that version's own manifest
   (`…/<project>/gallery@<key>.json`, the same shape). A version's manifest also has `version: {key, label, released_at}`.
   Only each listed version's `key`, `label` and `manifest`, and `version.key`, are read.
2. **Options**, JSON-shaped, every field optional:

   | Option | Default | Meaning |
   | --- | --- | --- |
   | `title` | `text.label` | The gallery's heading and accessible name. `null`: no heading, the name stays `text.label`. |
   | `headingLevel` | `2` | The heading's level, clamped to 1–4 (truncated to an integer). |
   | `id` | `"vg"` | The prefix of every id in the markup. |
   | `dimensions` | `[]` | The ways a screen's shots differ, over the two built in (Dimensions, below): `[{key, label?, missing?, values?: [{key, label?, below?}]}]`. |
   | `screens` | `{}` | `{"<screen key>": {title?, caption?}}`. |
   | `order` | `[]` | Screen keys in the order they show. |
   | `groups` | `{}` | `{"<group name>": {title?, size?, fit?, pageTitle?, description?}}`: a title over the manifest's; `size` (a value of the `size` dimension: `"desktop"` or `"phone"` by default), the size of the group's shots whose names give none, over the image's shape; `fit`, `"cover"` (the default: the image fills its card, cropped at the bottom) or `"contain"` (shown whole and centred, for a Mac app's windows); with `tabPaths`, `pageTitle` and `description`, the page's `<title>` and meta description while the group's tab shows (Tab URLs). |
   | `groupOrder` | `[]` | Group names in the order they show. |
   | `credit` | `false` | The "Screenshots by VisualCI" line; true adds it. |
   | `layout` | `"grid"` | `"grid"` or `"strip"`. |
   | `themeSwitch` | `true` | The theme's switch. Always false for the strip. Without it the gallery follows the page. |
   | `seeAll` | `null` | `{href, text?}`: a link under the gallery; `text` defaults to "See all screenshots". |
   | `preload` | `true` | Predictive preloading (Behaviour). `false` turns it off; `{fold?, count?, bytes?, parallel?}` sets its caps, the rest keeping their defaults (250, 500, 50000000, 4). |
   | `deepLinks` | `true` | The URL's hash names the shown tab, the open screen and the values chosen, so a link opens them (Deep links): `#iphone` for a tab. `false`: the gallery never changes the page's URL. |
   | `tabPaths` | `null` | Path mode (Tab URLs): each tab is a link to `{tabPaths}/{slug}` (`"/screenshots"` gives `/screenshots/iphone`), and the script switches tabs in place and moves the URL there. `null`: the tabs are buttons. |
   | `group` | the first | The group whose tab shows when the page loads, by its name or its slug: with `tabPaths`, the group the page's path names. A group the manifest has but that has no screens shows the first. |
   | `text` | `{}` | The gallery's own words, for another language or another tone (Text, below): any of its keys, each a string. |
   | `search` | `40` | The grid's search box, which filters the cards by title and caption across tabs (Search). A number: shown once the gallery has that many screens (in every group); `true`, always; `false`, never. The strip never has one. |
   | `zoom` | `true` | Zoom in the full-size view, by gestures and keys only (Zoom). `false` turns it off. |
   | `wrap` | `true` | Previous and next in the full-size view go round, from the last screen to the first and back. `false` stops them at the ends. |
   | `transition` | `"slide"` on mobile and tablet, `"none"` on desktop | How the full-size view goes from one picture to the next: `"none"` swaps it in at once, `"slide"` moves the old one out to the left as the new one comes in from the right (mirrored going back), `"crossfade"` fades one into the other. One kind for every device, or an object setting any of `mobile`, `tablet` and `desktop` (Devices). Every kind waits until the next picture has decoded; with prefers-reduced-motion it is `"none"`. |
   | `transitionDuration` | 250 for slide, 150 for crossfade | The transition's length in milliseconds, a whole number from 0 to 5000: one for every device, or an object by device like `transition`'s. |
   | `newBadges` | `false` | A New badge on each screen whose picture changed in the last so many days (New badges): `true` for 30, or a whole number of days from 1 to 3650. |
   | `versions` | `false` | The Version switch, when the manifest lists versions (Versions): `true` shows it. The grid only. |

   An option set to `null` is the same as leaving it out, except `title`, where `null` means no heading. An empty
   string is kept as it is. Each language takes them in its own spelling (`heading_level`, `group_order`, `theme_switch`, `see_all` in Ruby,
   Python and Rust) with the same meaning.

### Text

Every word the gallery itself writes, visible or for screen readers, comes from `text`. A key that's absent or null
keeps its default:

| key | default | where |
| --- | --- | --- |
| `label` | `Screenshots` | The default `title`, and the gallery's accessible name when `title` is null. |
| `open` | `{title}: view full size` | A card's link; `{title}` is the screen's title. |
| `previous` | `Previous screen` | The full-size view's previous button. |
| `next` | `Next screen` | Its next button. |
| `close` | `Close` | Its close button. |
| `back` | `Scroll back` | The strip's button that scrolls back. |
| `forward` | `Scroll forward` | The strip's button that scrolls forward. |
| `credit` | `Screenshots by {link}` | The credit line, when `credit` is true; `{link}` is the link to VisualCI. |
| `and` | ` and ` | Between the values an image stands for in its alt text (`Light and Dark`). |
| `search` | `Search screens` | The search box's accessible name and placeholder. |
| `empty` | `No screens match` | What the grid says when no screen matches the search. |
| `new` | `New` | The New badge. |
| `change` | `New in {title}: see what changed` | A New badge's accessible name when it links to the change (the screen's `change`); `{title}` is the screen's title. |
| `version` | `Version` | The Version switch's accessible name. |
| `latest` | `Latest` | The Version switch's value for the gallery as it is now (the main manifest). |

The words of the dimensions' switches are their labels (`dimensions`); the see-all link's is `seeAll.text`.

### Dimensions

A dimension is one way a screen's shots differ: its theme, its size, or one a site adds (a language, a plan). Each has
a `key`, a `label` (the switch's accessible name), what a card does when it has no shot for the chosen value
(`missing`), and its `values`, each a `key`, a `label` (the switch's text) and, for sizes, `below`. Two are built in,
in this order:

| key | label | missing | values |
| --- | --- | --- | --- |
| `theme` | `Theme` | `error` | `light` "Light", `dark` "Dark" |
| `size` | `Screen size` | `hide` | `desktop` "Desktop", `phone` "Phone" with `below` 768 |

The `dimensions` option changes them and adds others. An entry whose `key` is `theme` or `size` sets those of its
fields that aren't absent or null (`values` replaces the whole list); an entry with another key is a new dimension,
after the built-in ones in the option's order, with `label` defaulting to its key, `missing` to `first`, and `values`
required. A value's `label` defaults to its key.

- `missing`: `error`, every screen of a group must have a shot for every value of the dimension the group names
  (a theme's picture never stands in for another theme's); `hide`, a card with no shot for the value isn't shown
  while it's chosen (a desktop-only screen when Phone is chosen); `first`, the card shows its own first value (a
  screen not translated yet shows its first language).
- `below` (the `size` dimension only): a shot whose name gives a CSS width under it has that size (the smallest
  `below` that's over the width wins); a width no `below` is over has the first size with no `below`.

The theme is special in one way: before the script runs, and without its switch, the gallery follows the page's
`<html data-theme>`, else the reader's setting, between the values `light` and `dark` (Behaviour).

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
- `versions`, when present and not null, is an array of objects, each with a `key` matching
  `^[a-z0-9]+(-[a-z0-9]+)*$` that isn't `latest` and no other entry has, a non-empty string `label`, and a `manifest`
  that's an absolute URL as below ending in `@{key}.json`. `version`, when present and not null, is an object whose
  `key` is absent, null or a string. Else the error is `the gallery manifest's versions are invalid` (checked after the groups and their items).
- An item's `url` must be an absolute http or https URL: it starts with `http://` or `https://` (scheme in any case)
  and has no character from U+0000 to U+0020 or U+007F anywhere (browsers drop those, so `java\tscript:` would
  still run).
- `dimensions`: an array of objects with only `key`, `label`, `missing` and `values`. `key` matches
  `^[a-z0-9]+(-[a-z0-9]+)*$`, no two entries share one; `label` is absent, null or a string; `missing` absent, null,
  `"error"`, `"hide"` or `"first"`; `values` absent or null (only for `theme` and `size`) or a non-empty array of
  objects with only `key`, `label` and `below`. A value's `key` matches the same pattern, isn't made only of digits and
  doesn't end in `2x` (`2x` or `…-2x`), and no two values of all the dimensions together share one; its `label` is absent, null or a string; its
  `below` is absent, null or (in the `size` dimension only) a whole number from 1 to 1000000. The `size` dimension
  keeps at least one value with no `below`. A group's `size` option must be one of the `size` dimension's values.
- Options: `title` absent, null or a string; `headingLevel` an integer (then clamped to 1–4); `id` matching
  `^[A-Za-z][A-Za-z0-9_-]*$`; `screens` an object whose values are objects with only `title` and `caption`, each null
  or a string; `groups` the same with only `title` (null or a string), `size` (null or a string, a size value as above),
  `fit` (null, `"cover"` or `"contain"`), `pageTitle` and `description` (each null or a string); `order` and `groupOrder` arrays of strings; `credit` and
  `themeSwitch` booleans; `layout` `"grid"` or `"strip"`; `seeAll` an object with a string `href` and a `text` that's
  absent, null or a string; `preload` a boolean or an object with only `fold`, `count` and `bytes` (null or a whole
  number from 0 to 10^12) and `parallel` (null or a whole number from 1 to 8); `deepLinks` a boolean; `text` an object
  with only the keys of Text, each null or a string; `search` a boolean or a whole number from 0 to 1000000; `zoom` a
  boolean; `wrap` a boolean; `transition` one of `"none"`, `"slide"`, `"crossfade"`, or an object
  with only the keys `mobile`, `tablet` and `desktop`, each null or one of those; `transitionDuration` a whole number
  from 0 to 5000, or such an object of null or those numbers; `newBadges` a boolean or a whole number from 1 to 3650; `versions` a boolean; `tabPaths` a string
  starting with `/`, with no character from U+0000 to U+0020 or U+007F and no `?`, `#` or `\`; `group` a string, the
  name of one of the manifest's groups or the slug of one the gallery shows (a route's last segment). `seeAll.href` is an absolute URL as above, or a relative one: not empty, no character from
  U+0000 to U+0020 or U+007F, and not starting with a scheme (`^[A-Za-z][A-Za-z0-9+.-]*:`).
- The manifest is checked first, then the options in this order, and the first problem is the error: `headingLevel`,
  `title`, `id`, `dimensions`, `screens`, `groups`, `order`, `groupOrder`, `credit`, `themeSwitch`, `layout`, `seeAll`, `preload`, `deepLinks`, `text`, `search`,
  `zoom`, `wrap`, `transition`, `transitionDuration`, `newBadges`, `versions`, `tabPaths`, `group`.
- Other fields, in the manifest or the options, are ignored.

## Reading the manifest

- Renderers that fetch it (at build time, or a server's `fetch` helper) **fail** when it can't be read (a network
  error, a timeout, a status other than 200, JSON that doesn't parse) or has nothing to show. A static site's build
  fails; a request-time helper raises to its caller. There is no "the gallery is updating" page and no empty gallery
  (Nathan, 4 Dec 2026: "if visualci is down it should fail any static site build").
- Retries (the JS library tries 3 times, 20 s each, by default) are the renderer's choice. A manifest that was read
  but has nothing to show fails at once.
- `errors/*.json` are manifests every renderer must refuse, with the message in `errors/*.message`.
- **Pinning a version.** A renderer that fetches the manifest takes a `ref` beside the manifest's URL: a version's
  label or key, for a page that always shows that release (versioned docs). It reads that version's manifest in
  place of the main one: the URL with `@{KEY}` put before its final `.json`, where `KEY` is the ref with ASCII
  letters lower-cased, each run of characters other than `a`–`z` and `0`–`9` replaced by one `-`, and a `-` at
  either end removed (the server's own rule, so `v1.0.0+build.5` is `v1-0-0-build-5`). A `ref` that isn't a string,
  or whose `KEY` is empty or `latest`, or a URL that doesn't end in `.json`, is refused before anything is fetched:
  `gallery option ref is invalid`. Absent or null, the main manifest. `refs.json` lists cases: `{manifest, ref, url}`
  or `{manifest, ref, error}`.

## The model

Every renderer builds this, then renders it. `fixtures/<name>/model.json` is the model of
`fixtures/<name>/manifest.json` with `options.json`, as the JS library serializes it (two-space JSON, keys in the
order below, a newline at the end). Renderers in other languages compare it as data, not bytes.

```
{layout, themeSwitch, seeAll: {href, text} | null, title: string | null, label, headingLevel, id, credit,
 preload: null | "off" | {fold, count, bytes, parallel}, deepLinks, tabPaths: string | null, group,
 text: {label, open, previous, next, close, back, forward, credit, and, search, empty, new, change, version, latest},
 search: boolean, zoom: boolean, wrap: boolean,
 transition: {mobile, tablet, desktop}, transitionDuration: {mobile, tablet, desktop}, newBadges: number | null,
 dimensions: [{key, label, missing, values: [{key, label, below | null, shape: "landscape" | "portrait" | null}]}],
 groups: [{name, title, slug, fit, pageTitle | null, description | null, values: {"<dimension key>": ["<value key>", …], …}, screens: [{key, title,
   caption | null, since | null, change | null, variants: [{values: {"<dimension key>": "<value key>", …}, url, url2x | null, width, height,
     bytes | null, bytes2x | null, thumb: {url, width, height, bytes | null} | null, color | null, thumbhash | null}]}]}],
 versions: null | {current, latest, options, list: [{key, label, manifest}]}}
```

`dimensions` are the resolved list (Dimensions, above), in order, every field filled in. A size value's `shape` is
`portrait` when more of the variants at that size (in every group) are taller than wide (`height > width`) than
aren't, else `landscape`; other dimensions' values have `shape` null. A group's and a variant's `values` have a key
per dimension, in the dimensions' order; a group's lists are in the dimension's value order.

### A shot's name

Strip a trailing `.png`, `.jpg`, `.jpeg` or `.webp` (ASCII letters in any case). Split it on `/`: the last part is
`last`, the parts before it joined with `/` are `folder` (possibly empty). Split `last` on `-` into tokens.

1. A last token `2x` makes the shot a high-density copy (2x); drop it.
2. Peel tokens off the end, as long as one of these matches, trying them in this order:
   - the longest run of trailing tokens that, joined with `-`, is the key of a value of a dimension this name hasn't
     named yet: the shot has that value (`high-contrast` peels as one value when one is defined);
   - a token made only of ASCII digits, when the name hasn't given a width yet: the CSS width (its value: leading
     zeros don't count, so `0390` is 390).
3. When nothing peeled was a value (only a width, or nothing), or every token peeled and `folder` is empty, the
   peeling is undone (the 2x too): the key is the whole name without its extension, with no values and no width.
   The exception is a `last` that was only a width (and perhaps `2x`) under a `folder`: that width counts, so a
   theme-less app's `<screen>/<width>` shots pair into one screen per folder.
4. Otherwise, when tokens are left, the key is `folder/` (when there is a folder) followed by them joined with `-`;
   when none are left, the key is `folder`.

So `screenshots/app/billing/1440-dark-2x` is screen `screenshots/app/billing`, dark, CSS width 1440, 2x;
`ios/usage-light` is `ios/usage`, light; `pages-edit-changed-light-390` is `pages-edit-changed`, light, 390;
`issues/1440` and `issues/390` are screen `issues` at CSS widths 1440 and 390 (light, the theme's first value);
`overview-1440` and `light` are screens of those names, with no values.

Size: a value the name gives; else, with a CSS width, the size it falls under (`below`); else the group's `size`
option when set; else, for an image taller than it is wide (`height > width`), the size value with the smallest
`below`, and otherwise the first size value with no `below`.

### Pairing

For each manifest group, in order:

- A group's values for a dimension are those its items name (2x copies included, items that only have a 2x copy
  too), in the dimension's order; the size's are the sizes its items have. A group whose items name none of a
  dimension's values has that dimension's first value.
- For each item, in order, its combinations are every combination, one value per dimension, of the value its name
  gives, or every one of the group's values for a dimension it gives none of (a name with no theme stands for both
  themes). The item is filed under its screen key and each of its combinations:
  - A 2x item sets the variant's `url2x` and `bytes2x` (its `bytes`, else null), unless `url2x` is already set.
  - Any other item sets the variant's `url`, `width`, `height`, `bytes` (else null), `thumb` (`{url, width,
    height, bytes}` from the item's, `bytes` null when absent; else null), `color` and `thumbhash` (as read above,
    else null), unless they are already set (the first
    wins, so the same name on a second platform is ignored). When the name gives a CSS width `W` and the image is
    wider than `W`, it was taken at a higher density: `width` is `W` and `height` is
    `floor((2 * height * W + width) / (2 * width))` in integers (half rounds up). Otherwise both are the image's.
- A variant with no `url` (only a 2x copy) is dropped; a screen with no variants is dropped.
- Variants sort by their values, the first dimension first, each in its dimension's value order.
- Every kept screen must have a variant for each combination of: for each `error` dimension, every value any kept
  variant of the group has; for each other dimension, every value the screen's variants have. Screens are checked in the order their
  key first appears in the group, and each screen's combinations in the variants' order, so the first missing one is
  the same in every language. A missing combination is an error naming the screen, its group and the combination's
  value keys in the dimensions' order (`gallery screen status in group Web has no dark desktop screenshot`).

### Screens

- **Title:** `options.screens[key].title`, else the `title` of the first manifest item (in the group's order, 2x
  copies included) whose name gives the screen's key and has one, else made from the key: drop the longest run of
  leading folder parts that every kept screen key in the group shares (screens dropped above don't count) (folder parts
  are every part but the last), then make each remaining part's words, in order:
  1. Mark a lone lower-case letter before a capital: each match of `(^|[^A-Za-z0-9])([a-z])([A-Z])` becomes the three
     groups with U+001F between the second and third (so `iOS` and `iPhone` stay whole).
  2. Split camelCase: each match of `([a-z0-9])([A-Z])` gets a space between its groups (`newSession`).
  3. Split an acronym from the word after it: each match of `([A-Z])([A-Z][a-z])` gets a space between its groups
     (`APIKeys`).
  4. Remove every U+001F, replace each run of `-`, `_` and spaces with one space, and trim spaces.

  Each step replaces its matches left to right, without overlapping, as a regular expression's replace-all does. Then
  every word after the title's first (split on spaces, across parts) that matches `^[A-Z][a-z0-9]+$` is lower-cased
  (ASCII), join the parts with `, `, and upper-case the first character unless the first word has a capital after its
  first character (`screenshots/app/billing/free` among `screenshots/app/…` keys: "Billing, free"; `newSession`: "New
  session"; `APIKeys`: "API keys"; `iOSSettings`: "iOS settings"). Upper-casing uses the language's Unicode-aware
  upper case of that one character. A title made from a key is a last resort: give screens titles in visualci.yml.
- **Caption:** `options.screens[key].caption`, else the `description` of the first item, as for the title, that has
  one, else `null`.
- **Since:** the greatest `since`, comparing strings by code point, of the manifest items whose name gives the
  screen's key (2x copies included); items whose `since` is absent, not a string or empty don't count. `null` when
  none has one.
- **Change:** the `snapshot` of those items whose `since` is the screen's since: the first in manifest order that has
  one (a `snapshot` that's ignored, above, doesn't count). `null` when the since is null or none of them has one.
- **Order:** keys in `options.order` first, in that order; then the rest, by key, comparing strings by code point.

### Groups

- A group with no screens is dropped. A manifest with no groups left is an error.
- `title`: `options.groups[name].title`, else the manifest group's `title` when it isn't null, else its `name`.
- `fit`: `options.groups[name].fit`, else `"cover"`.
- `slug`: the name lower-cased (ASCII letters only: `A`–`Z` to `a`–`z`), each run of anything other than `a`–`z` and
  `0`–`9` replaced by `-`, leading and trailing `-` removed; `group` when nothing is left. A slug already taken by
  an earlier group (in manifest order) gets `-2`, `-3`, … appended to the base slug until it's free.
- `values`: the group's values for each dimension (Pairing), from its kept screens' variants.
- **Order:** names in `options.groupOrder` first, in that order (groups with the same name keep their manifest
  order); then the rest, in the manifest's order.

### The rest

`text` has every key of Text, filled in from the defaults. `title` is the option (`text.label` when absent), `label`
is the title or `text.label` when it's null,
`layout`, `themeSwitch` (`layout == "grid"` and the option isn't false), `seeAll` (`null`, or `{href, text}` with
the default text), `headingLevel`, `id`, `credit`, `deepLinks` (true when absent or null) as above. `tabPaths` is the option with its
trailing `/`s removed (`"/"` gives `""`), else null. `group` is the slug of the group the option names (by name, else by slug) when it's kept,
else of the first group (in order). Each group's `pageTitle` and `description` are its options', else null. `preload`: `null` when the option is absent, null or
true; `"off"` when false; else the caps with every key filled in from the defaults. `search` is true when the layout
is `grid` and the option is true, or a number no greater than the number of screens in every group (absent or null:
40); else false. `zoom` and `wrap` are the options, true when absent or null.
`transition` has a kind per device: the option's (its own entry when it's an object), else `"slide"` for mobile and
tablet and `"none"` for desktop. `transitionDuration` likewise has milliseconds per device: the option's, else that
device's kind's: 0 for none, 250 for slide, 150 for crossfade. `newBadges` is null when the option is absent, null
or false; 30 when true; else the number.

`versions` is null unless the option is true, the layout is `grid` and the manifest's `versions` has at least one
entry. Then:

- `list`: the manifest's versions, in its order, each `{key, label, manifest}`.
- `current`: `version.key` when it's a string that's the key of a listed version, else `"latest"`.
- `latest`: the main manifest's URL, the first listed version's `manifest` with its final `@{key}.json` replaced by
  `.json`.
- `options`: the options, for the browser to build another version's gallery the same way (Versions, below), as JSON
  with no white space: an object of the options of the table above that are present and not null (`title` kept when
  it's null), each as given; the keys of every object, at every level, sorted by code point; strings with `"`, `\`
  and U+0000 to U+001F escaped (as `\"`, `\\`, `\b`, `\t`, `\n`, `\f`, `\r`, else `\u00` and two lower-case
  hex digits) and nothing else; numbers as integers (every number an option takes is whole).

## The markup

`fixtures/<name>/gallery.html` is the exact output: every renderer produces it byte for byte. The JS library's
`src/render.ts` is the reference; this is what it does.

- Text and attribute values are escaped by replacing `&` `<` `>` `"` `'` with `&amp;` `&lt;` `&gt;` `&quot;` `&#39;`
  (in that order, `&` first), and nothing else. Attribute values are always in double quotes. Numbers are plain
  integers.
- The output is lines joined with `\n`, ending with `\n`. No indentation. Each line below is one line of output; a
  line in brackets is present only when its condition holds.
- `TEXT(key)` is `text`'s value for that key, escaped, with `{title}` (in `open` and `change`) or `{link}` (in `credit`) replaced,
  everywhere it appears, by what it stands for: the escaped screen title, or
  `<a href="https://visualci.com">VisualCI</a>`. Other braces are kept as they are.
- `h(n)` is the heading element `h<min(headingLevel + n, 6)>`. `B` is 0 when `title` is null, else 1.
- The starting choice `C`, one value per dimension: for the grid, the first group's first value of each (whichever group shows); for the
  strip, the first value of each dimension, in its order, that any group has. A group starts at `C(g)`: `C`'s value
  of each dimension when the group has it, else the group's first.
- A card's combination for a choice: the choice's value of each dimension, except each dimension other than a `hide`
  one that the card has no variant of the chosen value in (a `first` dimension's, or in the strip an `error`
  dimension's value the card's group doesn't have), which takes the value of the card's first variant. Then each of those, in the
  dimensions' order, takes instead the value of the card's first variant whose values match the combination's for
  every other dimension, when there is one. A card is **off** for a choice when some `hide` dimension's chosen
  value isn't among its variants'. A card's image for a choice is the one whose combinations include the card's
  combination.
- `DIMS`: for each dimension, `{key}:{missing}:{value keys joined with ","}`, joined with a space. `PORTRAIT`: the
  size values whose shape is `portrait`, joined with a space.
- The narrow size `N`: the last size value whose shape is `portrait` (sizes go from the widest down, so it's the
  phone's), if any. A group's narrow start `N(g)`, for the grid: `C(g)` with its size set to `N`, when the group has
  `N` and `C(g)`'s size isn't `N`; otherwise none. When there is one, it's what the script starts the group on, on a
  narrow screen (Behaviour), so the CSS can show it before the script runs.

```
<section class="vg" data-vg data-vg-layout="{layout}" aria-label="{label}" data-vg-dims="{DIMS}"[ data-vg-portrait="{PORTRAIT}" when not empty][ data-vg-theme-source="page" when !themeSwitch][ data-vg-preload="off" when preload is "off"][ data-vg-preload="fold={fold} count={count} bytes={bytes} parallel={parallel}" when preload has caps][ data-vg-links when deepLinks][ data-vg-zoom="off" when !zoom][ data-vg-wrap="off" when !wrap][ data-vg-transition="{transition.mobile} {transition.tablet} {transition.desktop}" data-vg-transition-ms="{transitionDuration.mobile} {transitionDuration.tablet} {transitionDuration.desktop}" when either differs from its default][ data-vg-new="{newBadges}" when newBadges]>
[<h(0) class="vg-title">{title}</h(0)>                                 when title isn't null]
[<div class="vg-versions" data-vg-options="{versions.options}">{VERSION SWITCH}</div>   when versions]
[<div class="vg-search"><input type="search" class="vg-search-input" id="{id}-search" aria-label="{TEXT(search)}" placeholder="{TEXT(search)}" autocomplete="off"></div>   when search]
… the grid's or the strip's lines …
[<p class="vg-see-all"><a href="{seeAll.href}">{seeAll.text}</a></p>    when seeAll]
[<p class="vg-credit">{TEXT(credit)}</p>   when credit]
<dialog class="vg-box" aria-labelledby="{id}-box-title">
<div class="vg-box-bar"><h(B) class="vg-box-title" id="{id}-box-title"></h(B)><div class="vg-controls">{BOX SWITCHES}{STEP(-1)}{STEP(1)}</div>{CLOSE}</div>
<div class="vg-box-view"></div>
</dialog>
</section>
```

with these fragments (no newlines inside them):

- `SWITCH(dimension, values, place, current)`, for a dimension with two or more `values`, `place` naming where it is
  (`panel-{slug}` or `box`) and `current` the value shown first:
  - with two or three values, segmented buttons:
    `<div class="vg-seg" role="group" aria-label="{dimension label}" data-vg-dim="{dimension key}">`, then for each
    value `<button type="button" data-vg-set="{value key}" aria-pressed="false">{value label}</button>`, then
    `</div>`;
  - with four or more, a select-only combobox (WAI-ARIA APG), where `L` is `{id}-{place}--{dimension key}`:
    `<div class="vg-combo" data-vg-dim="{dimension key}"><button type="button" class="vg-combo-button" role="combobox" aria-label="{dimension label}" aria-haspopup="listbox" aria-expanded="false" aria-controls="{L}">{current's label}</button><ul class="vg-combo-list" role="listbox" id="{L}" aria-label="{dimension label}" hidden>`,
    then for each value `<li role="option" id="{L}--{value key}" data-vg-set="{value key}" aria-selected="false">{value label}</li>`,
    then `</ul></div>`.
- `VERSION SWITCH`: a switch whose values are Latest (`{key: "latest", label: text.latest, manifest:
  versions.latest}`) and then the listed versions, each value's attributes `data-vg-set="{key}"
  data-vg-manifest="{manifest}"`, and the current value (`versions.current`) chosen in the markup:
  - with two or three values: `<div class="vg-seg" role="group" aria-label="{TEXT(version)}" data-vg-dim="@version">`,
    then for each value `<button type="button" data-vg-set="{key}" data-vg-manifest="{manifest}" aria-pressed="{true
    for the current value, else false}">{label}</button>`, then `</div>`;
  - with four or more, where `L` is `{id}-version`:
    `<div class="vg-combo" data-vg-dim="@version"><button type="button" class="vg-combo-button" role="combobox" aria-label="{TEXT(version)}" aria-haspopup="listbox" aria-expanded="false" aria-controls="{L}">{the current value's label}</button><ul class="vg-combo-list" role="listbox" id="{L}" aria-label="{TEXT(version)}" hidden>`,
    then for each value `<li role="option" id="{L}--{key}" data-vg-set="{key}" data-vg-manifest="{manifest}" aria-selected="{true for the current value, else false}">{label}</li>`,
    then `</ul></div>`.

  Labels and URLs are escaped. `@version` can't be a dimension's key, so the switch never meets a dimension's.
- `SWITCHES(values, place, current)`: `SWITCH` for each dimension in order with two or more of `values`, except the
  theme when `themeSwitch` is false.
- `BOX SWITCHES`: for the grid, `SWITCHES` of every value any group has, in each dimension's order, at `box`, current
  each dimension's first of them; for the strip, nothing.
- `STEP(-1)`: `<button type="button" class="vg-icon" data-vg-step="-1" aria-label="{TEXT(previous)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M15 6l-6 6 6 6"/></svg></button>`;
  `STEP(1)`: the same with `1`, `{TEXT(next)}` and the path `M9 6l6 6-6 6`; `CLOSE`:
  `<button type="button" class="vg-icon" data-vg-close aria-label="{TEXT(close)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M6 6l12 12M18 6 6 18"/></svg></button>`.

### The grid

With more than one group, the tabs:

```
<div class="vg-tabs" role="tablist" aria-label="{label}">
<button type="button" role="tab" id="{id}-tab-{slug}" aria-controls="{id}-panel-{slug}" aria-selected="{true for group, else false}" tabindex="{0 for group, else -1}">{name}</button>   (one line per group)
</div>
```

`group` is the model's: the group whose tab shows. With `tabPaths`, each tab is a link instead of a button:

```
<a role="tab" href="{tabPaths}/{slug}" id="{id}-tab-{slug}" aria-controls="{id}-panel-{slug}" aria-selected="{true for group, else false}" tabindex="{0 for group, else -1}"[ data-vg-page-title="{pageTitle}" when not null][ data-vg-page-description="{description}" when not null]>{name}</a>
```

Then for each group, `i` its index:

```
<div class="vg-panel" id="{id}-panel-{slug}" data-vg-shape="{the shape of C(g)'s size}"[ data-vg-narrow when N(g)][ role="tabpanel" aria-labelledby="{id}-tab-{slug}" with tabs][ hidden unless its slug is group]>
<div class="vg-bar"><h(B) class="vg-group-title">{group title}</h(B)>[<div class="vg-controls">{SWITCHES(the group's values, panel-{slug}, C(g))}</div> when not empty]</div>
<ul class="vg-grid">
{CARD(screen, C(g), every variant, h(B + 1), with caption, N(g))}   (one line per screen)
</ul>
</div>
```

After the last panel, when `search`:

```
<p class="vg-empty" role="status" hidden>{TEXT(empty)}</p>
```

### The strip

Every screen of every group, in order, that isn't off for `C`, in one row:

```
<div class="vg-panel" id="{id}-strip" data-vg-shape="{the shape of C's size}">
<div class="vg-strip"><button type="button" class="vg-icon vg-strip-prev" data-vg-scroll="-1" aria-label="{TEXT(back)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M15 6l-6 6 6 6"/></svg></button>
<ul class="vg-grid vg-track">
{CARD(screen, C, the variants whose values are the card's combination for C but for the theme, h(B), without caption)}   (one line per screen)
</ul>
<button type="button" class="vg-icon vg-strip-next" data-vg-scroll="1" aria-label="{TEXT(forward)}"><svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M9 6l6 6-6 6"/></svg></button></div>
</div>
```

### A card

`CARD(screen, choice, variants, heading, caption?, narrow?)`: the images, one for each set of the given variants with the same
`url`, `url2x` and thumb `url`, in the order of each set's first variant; `first` is the card's image for `choice`.

```
<li class="vg-card" data-vg-screen="{key}"[ data-vg-off when off for choice][ data-vg-narrow-off when narrow and off for narrow][ data-vg-fit="contain" when the group's fit is contain][ data-vg-since="{since}" when newBadges and since]><a class="vg-thumb" href="{first's url}" data-vg-open aria-label="{TEXT(open)}">{IMAGES}</a>[<a class="vg-new" href="{change}" aria-label="{TEXT(change)}" hidden>{TEXT(new)}</a> when newBadges and since and change][<span class="vg-new" hidden>{TEXT(new)}</span> when newBadges and since and no change]<heading class="vg-card-title">{title}</heading>[<p class="vg-caption">{caption}</p> when wanted and not null]</li>
```

An image, for its variants (`v` the first of them):

```
<img class="vg-img" data-vg-for="{COMBOS}"[ data-vg-shown="{SHOWN}"][ data-vg-narrow="{NARROW}"] src="{v.thumb.url, else v.url}"[ data-src-full="{v.url}" when thumb][ data-src-2x="{v.url2x}"][ data-vg-bytes="{v.thumb.bytes when thumb, else v.bytes}" when not null][ data-vg-full-bytes="{v.bytes}" when thumb and v.bytes isn't null][ data-vg-2x-bytes="{v.bytes2x}" when url2x and v.bytes2x isn't null][ data-vg-color="{v.color}" when not null][ data-vg-thumbhash="{v.thumbhash}" when not null] width="{v.width}" height="{v.height}" alt="{ALT}" loading="lazy" decoding="async">
```

- `COMBOS`: each variant's values joined with `.`, in the dimensions' order; the variants' joined with a space.
- `SHOWN`, the images shown before the script runs. When the group has both theme values `light` and `dark`: an image
  that is the card's image for `choice` with its theme set to `light` (the card's combination for that choice) gets
  `light`, for `dark` gets `dark`, for both
  `light dark` (the CSS follows the page, Behaviour). Otherwise the card's image for `choice` gets the empty string.
  Other images have no `data-vg-shown`.
- `NARROW`, the images a narrow screen shows before the script runs: with `narrow`, `SHOWN` worked out for `narrow`
  in place of `choice`. Without it, or for an image that isn't shown for `narrow`, no `data-vg-narrow`.
- `ALT`: the screen's title, then for each dimension the group has two or more values of, `, ` and the labels of the
  image's values of it (in the dimension's order) joined with `text.and` (`Billing, Light and Dark, Desktop`).

`width` and `height` stay the original's: a thumbnail has the same shape, and the full-size view and its fit rule use
them. The card's link is the original.

## A single screenshot

One screen's image, for a page or a README, from the same manifest: `screenshot(manifest, options)` gives HTML and
`screenshotMarkdown(manifest, options)` gives Markdown (`screenshot_markdown` in Ruby, Python and Rust). It needs no
script or stylesheet. `screenshots/` holds its fixtures: `manifest.json`, then `cases/<name>.json` (options) with the
exact output beside it in `<name>.html` and `<name>.md`, and `errors/<name>.json` (options every renderer refuses with
that manifest) with `<name>.message`.

| Option | Default | Meaning |
| --- | --- | --- |
| `screen` | (required) | The screen's key, as the gallery's `screens` and `order` name it. |
| `group` | the first group that has the screen | The group's name. |
| `theme` | the screen's first | A value of the `theme` dimension. Left out, a reader whose setting is dark sees the dark shot. |
| `size` | the screen's first that has the theme | A value of the `size` dimension. |
| `alt` | the screen's title | The image's alt text. |
| `link` | `false` | `true` links the image to its full-size original. |
| `thumb` | `false` | `true` shows the manifest's small copy, where it has one. |
| `loading` | `"lazy"` | `"lazy"` or `"eager"`. |
| `dimensions`, `groups` | | The gallery's options of those names, so the screen's shots pair as they do in the gallery. |

An option set to `null` is the same as leaving it out.

### Validation

The manifest is checked as the gallery's (Validation, above), then the options must be an object (else
`screenshot options must be an object`), then `dimensions` (with the gallery's message,
`gallery option dimensions is invalid`), then, in
this order, each failing with `screenshot option <name> is invalid`: `screen` (a non-empty string, else
`screenshot option screen is required`), `group` a string, `theme` and `size` a key of a value of their dimension,
`alt` a string, `link` and `thumb` booleans, `loading` `"lazy"` or `"eager"`. Then:

- With `group`: the first manifest group of that name (else `the gallery manifest has no group <group>`), which must
  have an item whose name's key (A shot's name) is the screen (else `gallery group <group> has no screen <screen>`).
  Without it: the first group that has one (else `the gallery manifest has no screen <screen>`).
- The model (The model, above) of a manifest of that one group (its `name` and `title`) whose items are the group's
  items with the screen's key, in order, with the options `dimensions` and `groups`. When every one of those items is
  a 2x shot, they're followed by a copy of each: its name with the extension and the last `-2x` removed, its `url`,
  its `thumb`, a `width` `W` of `floor((width + 1) / 2)` and a `height` of
  `floor((2 * height * W + width) / (2 * width))`. Otherwise the screen is the gallery's, a 2x shot only a 2x copy (an invalid `groups` fails with the gallery's message too,
`gallery option groups is invalid`, as the screenshot passes it to the gallery). So a
  screen that has only 2x shots shows them at half their size, and the gallery's errors (a missing combination, an
  invalid `groups`) apply to this screen alone. The model's one screen is the screen.

### The image

- The choice `C`, for each dimension in order: the `theme` or `size` option when given; else the value of the
  dimension in the screen's first variant whose values match `C`'s so far (else in its first variant). The variant
  `v` is the one whose values are `C`'s; when there is none, the error is the gallery's
  (`gallery screen billing in group Web has no dark desktop screenshot`), with `C`'s value keys in the dimensions'
  order.
- The dark variant `d`: when `theme` isn't given and `C`'s theme isn't `dark`, the variant whose values are `C`'s with
  the theme `dark`, when there is one and its `url` or `url2x` differs from `v`'s (a name with no theme stands for
  both, with the same image).
- The thumbs are used when `thumb` is true, `v` has one, and `d`, when there is one, has one too (so light and dark
  readers see the same size).
- A variant's image: with the thumbs used, the thumb's `url`, `width` and `height` and no 2x; else its
  `url`, `width`, `height` and `url2x` (none when it's null or the same as `url`, a 2x shot shown at half its size).
  `SRCSET` is the `url`, then, with a 2x, `, ` and the 2x's URL followed by ` 2x`.
- `ALT` is the `alt` option, else the screen's title (Screens, above: for one screen, its key's last part), with
  each run of spaces, tabs, `\n` and `\r` as one space and a space at either end removed (a blank line would end a Markdown image, or the HTML block
  a `<picture>` is in). `HREF`
  is `v`'s `url` (the original, even with `thumb`).

HTML, escaped as the gallery's markup (`IMG` the `<img>` of `v`'s image, `A` and `/A` present only when `link` is
true):

```
IMG:  <img src="{url}"[ srcset="{SRCSET}" with a 2x] width="{width}" height="{height}" alt="{ALT}" loading="{loading}" decoding="async">

without d:  [<a href="{HREF}">]{IMG}[</a>]
with d:     [<a href="{HREF}">]<picture>
            <source media="(prefers-color-scheme: dark)" srcset="{d's SRCSET}" width="{d's width}" height="{d's height}">
            {IMG}
            </picture>[</a>]
```

each ending with `\n`. Markdown has no size, so its image shows at the file's own (a 2x shot at twice the HTML's).
Markdown: with `d`, the HTML (GitHub and most renderers show a `<picture>` as it is);
without, `![{ALT}]({url})`, or with `link` `[![{ALT}]({url})]({HREF})`, then `\n`, where in `ALT` every ASCII
punctuation character (`!` to `/`, `:` to `@`, `[` to `` ` ``, `{` to `~`) gets a `\` before it, and in a URL each
`\`, `(`, `)` and `&` does.

## Behaviour

`hydrate(el)` (the JS library) works from the markup alone:

- The gallery has one choice: a value for each dimension, for every tab and the full-size view. A tab shows, for each
  dimension, the chosen value when the group has it, else its first, without changing the choice. Each card shows its
  image for the tab's values (A card), and a card that is off for them isn't shown; the switches show the tab's
  values. The script marks what is shown (`data-vg-shown=""` on images, `data-vg-off` on cards, the panel's
  `data-vg-shape`) and the CSS shows only that. Every attribute is `data-vg-*`, so a site's own `[data-theme]` rules
  don't reach the gallery.
- The first choice: `C` (The markup), except two. The theme is `<html data-theme>` when it names one of the gallery's
  themes, else `light` or `dark` by `prefers-color-scheme` when the gallery has that theme. The size, on a screen
  narrower than 48rem, is the last portrait size the gallery has (sizes go from the widest down). Before the script runs the CSS does the same for
  the theme, between `light` and `dark` (`data-vg-shown`), and for the size: on a screen narrower than 48rem, a tab
  marked `data-vg-narrow` has the portrait shape and shows its cards and images for that size (`data-vg-narrow-off`,
  `data-vg-narrow`), so nothing moves when the script runs. With a theme switch the reader then chooses; without one
  (`data-vg-theme-source="page"`) the gallery follows `<html data-theme>` as it changes. The section's
  `data-vg-theme` is the theme shown, once the script runs.
- A switch sets its dimension's value. Segmented buttons are toggle buttons (`aria-pressed`). A combobox follows the
  WAI-ARIA select-only combobox pattern: Enter, Space or Down opens its list on the current value, Up on the first,
  Home and End on the first and last; in the list, Up and Down move the active option (`aria-activedescendant`), Home and End go
  to the first and last, typing letters goes to the next option whose label starts with them, Enter or Space chooses
  it and closes, Escape closes without choosing, and Tab chooses it and moves on; a click on an option chooses it, a
  click outside closes. The button shows the chosen value's label, and the chosen option has `aria-selected="true"`.
- Tabs follow the WAI-ARIA tabs pattern: one panel at a time, arrow keys, Home and End, roving tabindex. The keys
  move only through the tabs the search leaves. A tab that's a link (`tabPaths`) works without the script; with it,
  Tab URLs below.
- Until an image loads, a card shows its placeholder: `data-vg-color` as the image's background colour and, over it,
  a blur drawn from `data-vg-thumbhash` (soft gradients of the colours the ThumbHash gives over the part of the image
  the card shows), both cleared when the image loads or fails. They're set through the DOM (`element.style`), never a
  style attribute, so a strict `style-src` still allows the gallery, and the blur is gradients, so `img-src` needn't
  allow `data:`. A card shown whole (`data-vg-fit="contain"`) keeps its own background: its picture doesn't fill it.
  The full-size view's picture, while it loads, has the card's thumbnail stretched over it when that has loaded,
  else the blur, over the colour; a picture shown whole has, meanwhile, the size it will have once loaded (its own,
  scaled down to fit the view), since without its pixels it would have none.
- A card is a link to the image it shows, so it works without the script, with a modified or middle click, and in a
  browser without `<dialog>`. Otherwise a click opens the full-size view: a modal `<dialog>` with the same switches
  (only the values the open screen has; a switch left with one value is hidden), previous and next (buttons and
  arrow keys) through the cards the tab shows, going round from the last to the first and back unless the section
  has `data-vg-wrap="off"`, where they stop at the ends (the button that can't move is disabled); with one card, both
  buttons are hidden. On a touch screen one finger swipes: once it moves sideways (more than 8 px, at least as much
  as down) the picture follows it, with the neighbour it would step to coming in from that edge; released past a
  third of the view's width, or flicked faster than 0.4 px/ms that way, it goes on to the neighbour at the finger's
  speed, otherwise it springs back. Where there is no neighbour (an end with wrap off) it rubber-bands and springs
  back. Pulling down instead (120 px, or a flick) closes the view. No swipe while zoomed in (the finger pans), and a
  second finger hands over to the pinch. The next picture is swapped in only once it has decoded, so the empty view
  never shows between two; until then the shown one stays (dimmed with `data-vg-loading` after 150 ms). The swap
  after a button or key is the device's transition (`data-vg-transition` and `data-vg-transition-ms`, else the
  defaults): instant, a slide in the step's direction, or a crossfade; none when the reader prefers reduced motion.
  Devices: a touch screen (`(pointer: coarse) and (hover: none)`) narrower than 768 px is mobile, a wider one is
  tablet, and anything else (a fine pointer, or hover) is desktop. Escape or a click on the backdrop
  to close, and focus back on the card. Opening it focuses the dialog itself (`tabindex="-1"`, `autofocus`), not
  its first switch, so a tap leaves no focus ring; Tab goes on to the switches. The view (`.vg-box-view`) takes focus (`tabindex="0"`), since it scrolls, and
  the title has `aria-live="polite"`, so a screen reader reads each screen's title as previous and next change it.
  The view shows the original (`data-src-full`, else `src`), with a
`data-src-2x` copy as its 2x source. An image opens whole, fitting the view with no scroll (the view and the dialog
  get `data-vg-fit`); a tall full-page capture is read by zooming in (Zoom). While the view is open the page behind it doesn't scroll, on touch screens too: `<html>` gets
  `overflow: hidden` (and `scrollbar-gutter: stable` when it scrolled), the body is fixed where the page was
  (`position: fixed`, `top` the scroll offset, `left: 0`, `right` the scrollbar's width), and closing puts both back
  and scrolls to the same place, instantly. The dialog and the view have `overscroll-behavior: contain`.
- The strip's buttons scroll it by most of its width (instantly with reduced motion) and are disabled at its ends,
  checked again when its width changes.
- An image that can't load is replaced by its alt text, in the same place.

### Search

With a `.vg-search-input` (the `search` option), every word typed (split on white space) must appear in a card's title
or caption, ignoring case and accents (Unicode NFD with the combining marks dropped). A card that doesn't match gets
`data-vg-unmatched` and isn't shown, a tab none of whose shown cards match is hidden, and when the shown tab is hidden
the first tab with a match is shown. When no tab has a match, `.vg-empty` shows, its words put back a moment later
so a screen reader announces them (a status that was hidden has nothing to announce). Previous and next step only through
the cards that match. An empty box shows everything again; the switches keep filtering what they did.

### Zoom

Unless the section has `data-vg-zoom="off"`, the full-size view's image zooms up to 8 times, and down to 1, where the
whole image fits the view, with no buttons: the
wheel with ctrl or cmd held (a trackpad's pinch), two fingers anywhere in the view on a touch screen (on the image or
the space around it), a double tap (2.5 times about the
tapped point, or back to 1 from any other zoom, gliding there), a double-click on the image (2 times, or back to 1), and `+` (or `=`), `-`
and `0` while the view has focus. The point under the pointer stays where it
is. The image grows in the layout and the view scrolls, so a finger or the wheel pans it, and a mouse drags it while
zoomed (the view gets `data-vg-zoomed`). Zoomed in, the arrow keys pan the image instead of stepping to another
screen; `0` goes back to 1. Two fingers belong to the gallery, not the browser: the zoom follows them from where the
gesture started (the distance between them over the distance at the start, so in and out are the same motion), the
point between them staying under them, and the image lands at that size when a finger lifts. Where the layout can't
keep it where the fingers left it (back at 1, or centred while it's smaller than the view), it glides there in about
0.2 s, or jumps with reduced motion. A double tap is two one-finger taps, each quick and still, the second within
300 ms of the first lifting and 30 px of it, with no pinch between; the first does what a tap always did, at once, and
the second is the gallery's alone (no click, and no page zoom). Every other zoom is instant. The box keeps one size from
open to close (the viewport's small height less 2rem): zooming, stepping to a screen of another shape and the browser's
toolbar never resize or move it; an image smaller than the view sits in its middle, a larger one scrolls inside it. Another screen, or closing the view, starts at 1
again.

### New badges

With `data-vg-new="{days}"`, each card's `.vg-new` badge shows when its `data-vg-since` is in the past and less than
that many days ago, by the reader's clock. It's decided in the browser, so a page built long ago never calls an old
screen new. `since` changes whenever a screen's picture does, so a restyle that changes every screen marks them all.
A badge with a `change` is a link to that page in VisualCI, beside the card's own link (never inside it).

### Versions

With a `.vg-versions` switch (the `versions` option), choosing a version reads its manifest (the value's
`data-vg-manifest`; Latest's is the main manifest) in the browser, builds the gallery from it with the options in
`data-vg-options`, and puts it in place of the gallery's contents (the section stays the same element), then hydrates
it again: the tab with the same slug is shown when there is one, the chosen values are kept where the version has
them, and the search box keeps its words. The full-size view closes. While the manifest loads the section has
`data-vg-loading` and `aria-busy="true"`; when it can't be read or shows nothing, the gallery stays as it was, the switch shows the version
it shows, and the section gets `data-vg-version-error` until the next choice. A manifest read once is kept for the
page's life, so going back is instant. Every version's switch lists the same versions, so the reader can go on to
any other.

### Deep links

With `data-vg-links` (the `deepLinks` option), the page's URL hash names what the gallery shows:
`#{id}[@{version key}][/{tab slug}][/{screen key}][?{dimension key}={value key}&…]`, each part percent-encoded (a
screen key keeps its `/`). The version is there while the gallery shows a version other than the one its markup was
rendered with (`latest` for Latest, on a page pinned to a version). The tab is there when the gallery has tabs that
are buttons (with `tabPaths` the path names it: Tab URLs); the screen while the full-size view is open; a value for each dimension the gallery has two
or more values of, in the dimensions' order, when it isn't the value the gallery started with (the markup's, or the
page's theme; never the theme when the gallery follows the page): `#vg/iphone/ios/approval?theme=dark`. When the hash
would name only a tab, it's that tab's slug alone: `#iphone`.

- **Written** when the reader changes something: a tab, a switch, the full-size view opening, stepping or closing.
  Choosing a tab adds a history entry (`history.pushState`), so Back goes to the tab before, except within a second of
  the last tab chosen (arrow keys running through the tabs), which replaces it; everything else replaces the entry
  (`history.replaceState`). Neither scrolls the page or fires `hashchange`. Never written on load, and never because
  the page's theme changed.
- **Read** on load, on `hashchange` and on `popstate`, when the hash's first part is the gallery's `id` (another
  gallery's, or a heading's, is left alone) or the hash is just one of its tab slugs: its values are chosen, its tab
  is shown, and its screen opened in the full-size view (closed when the hash names none). An empty hash, on
  `hashchange` or `popstate`, goes back to the tab, values and version the gallery started with. A version the switch lists that isn't the one shown is loaded first (Versions),
  then the rest applied to it; a hash with no version, on a gallery showing another version than its markup's, goes
  back to the markup's. A version, tab, screen, dimension or value the gallery doesn't have is ignored, as is
  a screen that's off for the choice. On load, a hash that names the gallery or one of its tabs but no screen scrolls
  the gallery into view.

### Tab URLs

With `tabPaths`, each tab is a link to its own page, `{tabPaths}/{slug}`, which a site builds as a page of its own
(each with the gallery's `group` set to that tab's group, and its own title, description and canonical URL), so a
link, a reload or a search engine lands on that tab. Without the script the links simply go there. With it:

- A click on a tab (the main button, no modifier key) or the keys choosing one switches to it in place, as any tab,
  and moves the URL to the tab's `href` with `history.pushState` (a second after the last, `replaceState`, as above),
  keeping the hash only when it names a screen. The page's `<title>` becomes the tab's `data-vg-page-title` and its
  `<meta name="description">` the tab's `data-vg-page-description`, when the tab has them, and its
  `<link rel="canonical">`, when the page has one, the tab's URL. A middle click or one with a modifier key opens
  the link as a link.
- On `popstate`, a path that's one of the tabs' `href`s shows that tab, with its title, description and canonical.
- On load, when the path (without a trailing `/`) is one of the tabs' `href`s and isn't the shown tab's, that tab
  shows: a one-page site can serve every tab's path with the same page (a rewrite) instead of a page for each.

### Preloading

Unless the section has `data-vg-preload="off"` (or `hydrate(el, {preload: false})`), the gallery preloads the images a
reader is likely to look at next. It starts after the page's load event, in idle time (`requestIdleCallback`), with at
most `parallel` requests at once at low fetch priority, so it never competes with the page.

- **The order**, thumbnails (the cards' `src`) before full-size images at every stage: the shown tab's cards above the
  fold (in the viewport), each card's image for the tab's values; the rest of the shown tab; the cards above the fold of every other tab,
  from the next one on (hidden tabs can't be measured: their fold is estimated from the shown tab's, a portrait card
  being half as wide as a landscape one); the rest of each other tab, one at a time; the same again for each other
  theme the gallery has, in order;
  then the full-size images (`data-src-full`, or `data-src-2x` on a high-density screen) in the same order. An image
  shown for more than one theme is fetched once.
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
