---
name: visualci-config
description: "Writes and edits visualci.yml: ignore rules scoped to snapshot globs (JSON paths and regular expressions for text, masked regions and rectangles for screenshots, text patterns masked on PDF pages), thresholds, a tolerance for how much of a page may change, which pages of a long PDF to compare, PDF rendering, the CI mode and what to upload. Use when the user wants to ignore volatile values such as timestamps or IDs, leave a part of a screenshot that differs on every run (a status bar, a tab bar's glass effect) out of the diff, mask a date or object address printed in a PDF, change thresholds or the CI mode, or keep VisualCI settings in the repository. Not for per-snapshot ignores in a single test."
license: Apache-2.0
metadata:
  docs: https://visualci.com/docs/reference/config.md
---

<!-- Generated from frontend/content/docs/reference/config.md by frontend/scripts/skills.mjs. Edit the page. -->

# visualci.yml

`visualci.yml` at the root of your repository holds the project's settings in code. `visualci build create` finds it, checks it and sends it with the build. Each build uses its own commit's file, so a change to it in a pull request applies to that pull request's builds, and reaches the default branch when the pull request merges.

```yaml
# yaml-language-server: $schema=https://visualci.com/visualci.schema.json
project: acme/web
ignore:
  - snapshots: "api/invoices/**"
    json_paths: ["$.generated_at", "$.items[*].id"]
  - snapshots: "api/**/request_log.json"
    json_paths: ["$..request_id"]
  - snapshots: "emails/*.html"
    text_patterns: ['Sent \d{4}-\d{2}-\d{2}']
  - snapshots: "ios/**"
    region: { bottom: 150 }
threshold:
  "screenshots/**": 0.1
  "pdfs/**": 0
anti_aliasing:
  "screenshots/charts/**": count
max_changed:
  "screenshots/charts/**": 200px
pages:
  "pdfs/reports/**": 1-3,last
pdf:
  engine: pdfbox
  dpi: 140
ci_mode: review
uploads:
  - path: spec/artifacts
  - path: src
    from: auto
```

The CLI looks for `visualci.yml`, `.visualci.yml`, `visualci.yaml` or `.visualci.yaml`, from the working directory up to the repository's root. `VISUALCI_CONFIG` names a file somewhere else. An invalid file stops `build create` with the error, so a build never runs with settings you didn't mean.

## Where settings come from

- A field in the file wins for that build.
- A field the file leaves out comes from the project's **Settings** tab (or `update_project` over MCP).
- A setting on one snapshot (`--threshold`, `--engine`, a test's `ignore`) wins over both.
- A threshold or anti-aliasing setting none of these sets is the default for the snapshot's kind: a screenshot is compared at 0.05 with anti-aliasing ignored, and a PDF's pages exactly.

The build's page shows the file it was sent, and `get_build` returns it as `config`. A text snapshot's page lists the ignore rules applied to it and where each came from.

## Fields

| Field | What it does |
| --- | --- |
| `project` | `organization/project`. The token decides the project; the CLI warns when this names a different one. |
| `ignore` | What changes on every run: values in text snapshots, and areas of screenshots and pages. A list of rules; see below. When the file has `ignore`, the project's own rules aren't used. |
| `threshold` | How different a pixel's colour may be before it counts as changed, from 0 to 1, checked pixel by pixel. 0 compares exactly. 0.01 lets a pixel move about 2 to 3 levels (out of 255) in a grey, 0.05 about 13, and 0.1 about 26. It never counts pixels: one pixel past the threshold is a change, unless `max_changed` allows it. A solid area that changed a little at every pixel counts even under it ([faint changes](https://visualci.com/docs/screenshots.md#thresholds)). One number for every snapshot, or a map of snapshot globs to thresholds. When several globs match, the longest glob (by its length in characters) wins. Without one, a screenshot is compared at 0.05 and a PDF exactly. |
| `anti_aliasing` | Whether pixels that look like anti-aliasing (a text or shape edge drawn a shade lighter or darker) count as changes: `ignore` or `count`. `ignore` skips them at any threshold, 0 included. One value for every snapshot, or a map of snapshot globs to values (the longest glob wins). Without one, screenshots ignore them and PDFs count them. |
| `max_changed` | How much of a page may change and still not count as a change: a pixel count (`200px`) or a percentage of the page (`0.5%`), counted after the threshold and masks. One value, or a map of snapshot globs to values (the longest glob wins). Without one, a screenshot may change 4 pixels and a PDF none. See [Tolerance](#tolerance). |
| `pages` | Which of a PDF's pages to compare: page numbers, ranges and `last`, separated by commas (`1-3,last`), or `all`. One value, or a map of snapshot globs to values (the longest glob wins). Without one, every page is compared. See [Pages](#pages). |
| `pdf.engine` | `pdfbox` or `mutool`. |
| `pdf.dpi` | Render resolution, 36 to 600. |
| `ci_mode` | `review`, `wait` or `strict`. The file can only make the project's mode stricter (in that order); a looser value is ignored, with a warning on the build. See [GitLab CI](https://visualci.com/docs/ci/gitlab.md#without-the-bot). |
| `group_depth` | Large suites: how many leading path segments of a snapshot's name make its group, for runs checked by group (500 or more snapshots). By default, all but the last two. See [Large suites](https://visualci.com/docs/reference/credits.md#large-suites). |
| `uploads` | What a bare `visualci upload` sends: a list of `path` (relative to the file), with optional `from` (`jest`, `vitest`, `insta`, `syrupy`, `rspec` or `auto`), `prefix` and `format`. |
| `gallery` | Screenshots to publish at public URLs, in groups: `groups` is a list of `name`, an optional `title`, and `include` (snapshot globs); `environment` names the environment it shows (default `ci`; see [Publish from your laptop](https://visualci.com/docs/gallery/without-ci.md)). `entries` gives screens a `title` and a `description`, by snapshot name or glob, and `strict: true` fails a build that sends a published screenshot without a title ([Titles and descriptions](https://visualci.com/docs/gallery.md#titles-and-descriptions)). Nothing is public unless a group includes it and the project's gallery is on (a new project's starts off). See [Public gallery](https://visualci.com/docs/gallery.md). |
| `local` | [Local VisualCI](https://visualci.com/docs/local.md)'s settings, which the hosted service ignores. See [Local VisualCI](#local-visualci). |
| `derived` | Snapshots that are pictures of other snapshots, such as a landing page that shows your app's screens: a list of `snapshots` (a glob) and `from` (one glob or a list, the snapshots they show). See [Derived snapshots](#derived-snapshots). |

Unknown fields are errors in `visualci config check` (and `check_config`) and inside a section, so a misspelt field doesn't pass unnoticed. A top-level field the server doesn't know yet (one from a newer VisualCI) is left out, and the build's warnings name it.

## Ignore rules

Each rule names the snapshots it applies to with `snapshots`, a glob over snapshot names as VisualCI shows them. Those names leave out the directory you uploaded: `visualci upload api` (or `uploads: [{path: api}]`) sends `api/invoices/show.json` as `invoices/show`, so its rule is `snapshots: "invoices/**"`, not `"api/invoices/**"`. `visualci config check` warns about a rule that matches none of the files under `uploads`, and a build lists any rule that matched none of its snapshots, nor any snapshot of the project's other suites (a visualci.yml the suites share has rules for each other's snapshots). There are no global rules: a rule without `snapshots` is an error. Use `"**"` when a rule really is for every snapshot.

- `*` matches within one segment of the name and `**` across segments: `api/*/log.json` matches `api/users/log.json`, and `api/**` matches everything under `api/`.
- `json_paths` replace values in JSON snapshots: `$.generated_at`, `$.items[*].id`, `$..request_id` (that key at any depth), `$["odd key"]`.
- `text_patterns` are regular expressions, matched in every text format after normalizing.

Matching values become `[ignored]` on both sides before comparing. A new rule takes effect on the next build, without approving the baseline again.

### Masking part of an image

For screenshots and PDF pages, a rule can leave areas of the image out of the diff instead:

```yaml
ignore:
  - snapshots: "ios/**"
    region: { bottom: 150 }        # the bottom 150 px: a tab bar that renders a little differently each run
  - snapshots: "screenshots/app/**"
    rects: [{ x: 0, y: 0, width: 300, height: 40 }]
```

- `region` masks bands along the image's edges, each this many pixels deep: `top`, `bottom`, `left` and `right`, one or more of them. `{ bottom: 150 }` stays at the bottom of a screenshot of any height.
- `rects` masks rectangles, from the image's top-left corner: `x`, `y`, `width` and `height`.
- Sizes are in pixels of the image as uploaded (for a PDF, the rendered page at its DPI): a 3x screenshot's 150 px is 50 points.

Pixels inside a masked area aren't compared. A page that differs only inside them is `masked` and its snapshot unchanged; a change partly outside is reported by the regions outside alone. The review page hatches the masked areas over the images and the diff, `get_snapshot` lists them per page as `masked` (with `masked_pixels`, the differing pixels they hid), and the pull request comment says how many areas of each image it shows were masked. Masks are applied when VisualCI compares, so a new mask takes effect on the next build without approving the baseline again. A rule can combine a mask with `json_paths` or `text_patterns`; each part applies to the snapshots it fits. At most 100 regions and rectangles in all.

Mask only what really varies from run to run. A masked area hides every change in it, real ones too.

### Masking text on PDF pages

A date, a time or an object's address printed in a PDF moves around with the text, so a fixed rectangle doesn't fit it. `pdf_text_patterns` mask wherever matching text is drawn instead:

```yaml
ignore:
  - snapshots: "reports/**"
    pdf_text_patterns:
      - 'Generated \d{4}-\d{2}-\d{2} \d{2}:\d{2}'   # a footer's date and time
      - '0x[0-9a-f]+'                               # <Style object at 0x7f3a2b10c0>
```

- Each pattern is a regular expression, matched against each line of a page's text. Where it matches, the box around the matched characters isn't compared, on the base page and the head page alike: text that moved is masked where it was and where it is now.
- The matched text also drops out of the page's text diff (it reads `[ignored]`), so it doesn't make the page a change through its text either.
- A match covers only the characters it matched. When the replacement is longer or shorter (`9:59` becoming `10:00`), the rest of its line moves along, and that shift isn't masked: anchor the pattern to the end of a line, or mask the whole line with a rectangle.
- A match stays within one line, and text that isn't horizontal isn't matched.
- `text_patterns` don't apply to PDF pages, so an existing rule never starts masking PDFs. Only `pdf_text_patterns` do.
- At most 20 patterns per rule, and 200 masked matches per page.

The review page hatches each match like any masked area, and hovering over or focusing one names its pattern. The first build after you add a rule draws the matching PDFs again, base included, to read where their text is. A build may take longer then; nothing needs approving again. The CLI reads `pdf_text_patterns` from version 0.2.47. Older versions refuse the file because of the unknown field.

Rules can also be set next to the assertion, for one snapshot only. The [Ruby helpers](https://visualci.com/docs/screenshots/rspec.md) take `ignore:`, and an upload manifest entry takes `"ignore": {"json_paths": [...], "text_patterns": [...]}`.

## Tolerance

`max_changed` lets a page with a few changed pixels pass, for screenshots that differ slightly on every run (a chart's antialiasing, a font's hinting) where a mask would hide too much:

```yaml
max_changed:
  "screenshots/charts/**": 200px   # up to 200 changed pixels per page
  "pdfs/**": 0.5%                  # up to 0.5% of each page's pixels
```

- It counts the pixels left changed after the threshold and masks, per page.
- A page within it is `within tolerance`: its snapshot isn't a change to review, but the snapshot's page and `get_snapshot` (`state: within_tolerance`) still show it with its changed pixels.
- It's measured from the image someone last saw (the approved baseline), not from the last build it let through, so small changes can't add up unseen: once the total passes the tolerance, the page is a change.
- A page that changes size always counts as a change.
- The project's **Settings** tab (or `update_project`'s `max_changed`) sets one value for every snapshot; the file's value for a snapshot wins over it.
- The CLI reads `max_changed` from version 0.2.46; older versions refuse the file as having an unknown field.

When nothing sets a tolerance, a screenshot may change 4 pixels. A GPU or browser can leave a speck in one render and not the next (one pixel along a map's line, say), and a speck alone isn't worth a review. The page shows as within tolerance, marked as the default (`max_changed_default: true` in `get_snapshot`). PDFs and text snapshots have no default tolerance. `max_changed: 0px` turns it off, and any value you set replaces it. Local VisualCI uses the same default.

A tolerance can let a real change through: a small change, such as a digit in a total, may change fewer pixels than the limit. Keep it as small as works, and scope it to the snapshots that need it.

## Pages

`pages` compares only some of a PDF's pages, for long documents where the pages that matter are a known few (a report's summary and totals, say):

```yaml
pages:
  "pdfs/reports/**": 1-3,last   # the first three pages and the last
  "pdfs/statements/**": 1
```

- Pages are numbered from 1. `last` is each document's own last page, so a report that grows a page still compares its new last page with the old one.
- Every page is still drawn and lined up with its base, so a page inserted near the start doesn't shift the rest out of their pairs. A page pair is compared when either side is selected.
- A page outside the selection that differs from its base is `not compared`: shown on the snapshot's page (`state: not_compared` in `get_snapshot`), but never a change to review. A page outside it that hasn't changed is unchanged.
- A build is charged for every page drawn, as without `pages`.
- When a later build compares those pages again (a wider `pages`, or none), it shows every change they had since they were last compared.
- Images and text snapshots are a single page, so `pages` doesn't apply to them.
- Local VisualCI compares the same pages.
- CLI versions up to 0.2.94 refuse a file with `pages` as having an unknown field.

## Derived snapshots

A page that shows screenshots of your own app changes whenever those screens do. Once a screen's change is approved, there's nothing left to review in the picture of it. `derived` says which snapshots are such pictures and what they show:

```yaml
derived:
  - snapshots: "screenshots/landing/**"
    from: ["screenshots/app/dashboard/**", "screenshots/app/settings/**"]
```

Your test sends, with each such snapshot, where it draws each source: `meta.derived_rects`, a list of `[x, y, width, height, "source name"]` in the screenshot's own pixels. The [Playwright page](https://visualci.com/docs/screenshots/playwright.md#pictures-of-other-screens) shows how to read them from the page.

A derived snapshot's change settles, approved by VisualCI without a review, when all of these hold:

- Its rectangles are the ones its approved version had. A moved or resized rectangle could cover anything, so it proves nothing.
- Every changed pixel lies inside the rectangles.
- Every rectangle with changed pixels draws a source that changed or was added in the same build. A tile whose screen didn't change, or whose test was deleted, has to stay as it was.
- Every source in the build is approved or unchanged, and none failed.
- Nothing in the build failed, and its `visualci.yml` item, if it has one, is approved. A project with no approved build yet has nothing to check the rule against, so nothing settles by it until one is approved.

It settles when the build finishes, or later, as soon as the last of its sources is approved. If one of them is rejected afterwards, the derived snapshot waits for a review again.

Anything else waits for a review like any change, and the build page says why:

- "Changed outside the screens it shows": the page's own text or layout changed.
- "Changed where it shows a screen that didn't change".
- "The screens it shows moved since its approved version".

A snapshot sent without rectangles is an ordinary change. While its sources wait, it says "Settles when its sources are approved: 2 of 4 still waiting". Once settled, it says "Settled: made of 4 approved snapshots (screenshots/app/dashboard, …)". The build page, `get_build` and the pull request check show the same.

A derived snapshot is never a source, of its own rule or another one. When several rules name a snapshot, it has all their sources. A tile counts as long as its source changed at all, so the rectangles are what a reviewer approves: check them when a derived snapshot is first added or its rectangles move. Its snapshot page outlines each rectangle with its source's name then (on any other change, with the Boxes highlight), and `get_snapshot` shows them in `meta`.

## Local VisualCI

`local` holds [Local VisualCI](https://visualci.com/docs/local.md)'s settings. `threshold`, `anti_aliasing`, `max_changed`, `pages` and `ignore`'s image masks apply to it as to the hosted service.

| Field | What it does |
| --- | --- |
| `local.results` | Where `visualci verify` writes what it found (the results as JSON, diffs and copies of the files), relative to this file. Default `.visualci`. |
| `local.snapshots` | A list of mappings: where the tests write new files, and where each one's reference is. `visualci init` proposes them. |

Each mapping is one of three kinds ([Mappings](https://visualci.com/docs/local.md#mappings)):

| Field | What it does |
| --- | --- |
| `new` | Where the tests write new files: a pattern with `{path}`, or `{dir}`, `{name}` and `{ext}`, such as `screenshots/{path}` or `**/{name}.received.{ext}`. |
| `reference` | Each new file's reference, from the same placeholders: `references/{path}` or `{dir}/{name}.verified.{ext}`. |
| `complete` | `true` when the tests write every file on every run, so a reference with no new file was removed. Default `false`. |
| `references` | Instead of `new` and `reference`: a glob of committed files the tests rewrite in place, such as `tests/**/*-snapshots/**/*.png`. |
| `against` | With `references`: `git`, to compare the working tree with a commit (`visualci verify --against`, default `HEAD`). |

## Changes to the file are reviewed

The file can change what counts as a change, so a pull request can't use it to let changes through unseen. A build gets a `visualci.yml` item to review when its settings could hide something its base build's would show. That's a new or wider rule, a new masked area, a higher threshold, anti-aliasing newly ignored, a new or larger `max_changed`, fewer `pages`, or any change to `derived`. The item shows the rules, thresholds and tolerances before and after, and it has to be approved like any other change.

Removing rules or lowering a threshold or tolerance needs no review, unless removing a tolerance leaves its snapshots with a larger one (a broader glob's, or the project's).

## Checking the file

```sh
visualci config check   # exits 1 and prints the problem when the file is invalid
visualci config schema  # prints the JSON Schema
```

A coding agent checks it over MCP with `check_config`, passing the file's text: the same parser and the same messages, with no CLI to install.

The schema is also at [visualci.com/visualci.schema.json](https://visualci.com/visualci.schema.json). Editors with the YAML language server validate the file and complete its fields when it starts with the `# yaml-language-server` comment above.

This skill is the page https://visualci.com/docs/reference/config.md. All of VisualCI's documentation: https://visualci.com/llms.txt
