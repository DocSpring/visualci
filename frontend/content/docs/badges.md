---
title: README badges
description: Two badges for a public project's README, how many snapshots its approved baselines hold and whether its newest default-branch build passed, in shields.io's styles.
---

A public project has two badges, both about its default branch, where every change shown has been approved:

![visual tests: 1,284 snapshots](/docs/badges/coverage.svg) ![visual tests: passing](/docs/badges/passing.svg)

Copy them from the project's **Settings**, under **README badges**, or ask an agent: VisualCI's MCP server gives the same Markdown in `get_project` (`badges`).

## The Markdown

```markdown
[![Visual tests](https://app.visualci.com/badge/<org>/<project>.svg)](https://app.visualci.com/<org>/<project>)
[![Visual tests status](https://app.visualci.com/badge/<org>/<project>/status.svg)](https://app.visualci.com/<org>/<project>)
```

Each links to the project's builds. In HTML:

```html
<a href="https://app.visualci.com/<org>/<project>"><img alt="Visual tests" src="https://app.visualci.com/badge/<org>/<project>.svg"></a>
<a href="https://app.visualci.com/<org>/<project>"><img alt="Visual tests status" src="https://app.visualci.com/badge/<org>/<project>/status.svg"></a>
```

## Coverage

`/badge/<org>/<project>.svg` counts the snapshots in the default branch's approved baselines: what its next build compares with, across every suite. A change waiting for review counts once it's approved.

![visual tests: 1,284 snapshots](/docs/badges/coverage.svg)

A project of PDFs only counts their pages, and one of text snapshots only counts those:

![visual tests: 312 PDF pages](/docs/badges/coverage-pdf.svg) ![snapshots: 13,005](/docs/badges/coverage-text.svg)

## Status

`/badge/<org>/<project>/status.svg` reads `passing` unless the newest finished default-branch build of a suite failed: a render or upload error, or a build that was never finalized and timed out. A rejected change isn't a failure.

![visual tests: passing](/docs/badges/passing.svg) ![visual tests: failing](/docs/badges/failing.svg)

## Styles

Add `?style=flat-square` or `?style=for-the-badge`, as on shields.io. `flat` is the default.

![visual tests: 1,284 snapshots, flat-square](/docs/badges/coverage-flat-square.svg) ![visual tests: passing, flat-square](/docs/badges/passing-flat-square.svg)

![VISUAL TESTS: 1,284 SNAPSHOTS](/docs/badges/coverage-for-the-badge.svg) ![VISUAL TESTS: PASSING](/docs/badges/passing-for-the-badge.svg)

For any other shields.io style, or a different label or colour, use the same badge in shields.io's endpoint format: `/badge/<org>/<project>.json` and `/badge/<org>/<project>/status.json`.

```markdown
![Visual tests](https://img.shields.io/endpoint?url=https://app.visualci.com/badge/<org>/<project>.json&style=plastic)
```

## Private projects

Badges are for public projects: a project is public when its linked repository is ([public projects](/docs/reference/access/#public-projects)). A private project's badge, and one for a project that doesn't exist, are the same grey badge, so a badge never shows whether a private project is there:

![visual tests: unknown](/docs/badges/unknown.svg)

## Updates and cost

A badge updates within a minute of a default-branch build finishing, failing or being approved, and of its repository being made public or private. Badges cost no credits. After an organization is renamed, its old badge URLs redirect to the new ones.
